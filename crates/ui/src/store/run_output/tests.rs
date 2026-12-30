use super::*;
use crate::{
    i18n::{LanguageOption, init_i18n},
    services::set_app_services,
};
use nsh_testing::Headless;
use open_deveco_core::{
    AppServices, BuildArtifact, BuildService, BuildTarget, CoreError, CoreResult, Deployment,
    LaunchConfig, ModuleInfo, ModuleKind, RunConfiguration,
};
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

#[derive(Default)]
struct Fixture {
    launches: AtomicUsize,
    launched_configs: Mutex<Vec<LaunchConfig>>,
    installed: AtomicUsize,
    stopped: Mutex<Vec<(String, String)>>,
    fail_stop: AtomicBool,
    streaming: AtomicBool,
    private_logs: AtomicBool,
    open_streams: Arc<AtomicUsize>,
    stop_entered: Mutex<Option<mpsc::Sender<()>>>,
    stop_release: Mutex<Option<mpsc::Receiver<()>>>,
    launch_messages: Mutex<Vec<String>>,
}
impl DeviceService for Fixture {
    fn name(&self) -> &'static str {
        "fixture"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        Ok(Vec::new())
    }
    fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
        self.installed.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    fn launch_ability(&self, c: &LaunchConfig) -> CoreResult<String> {
        self.launches.fetch_add(1, Ordering::Relaxed);
        self.launched_configs.lock().unwrap().push(c.clone());
        if c.device_id == "tablet" && !self.private_logs.load(Ordering::Relaxed) {
            return Err(CoreError::ProcessFailed("launch denied".into()));
        }
        Ok("ability started".into())
    }
    fn resolve_pid(&self, _: &str, _: &str) -> CoreResult<Option<u32>> {
        Ok(Some(42))
    }
    fn drain_launch_messages(&self) -> Vec<String> {
        std::mem::take(&mut *self.launch_messages.lock().unwrap())
    }
    fn supports_run_log(&self) -> bool {
        self.private_logs.load(Ordering::Relaxed)
    }
    fn open_run_log(
        &self,
        device: &str,
        pid: u32,
    ) -> CoreResult<Box<dyn open_deveco_core::services::RunLogStream>> {
        self.open_streams.fetch_add(1, Ordering::Relaxed);
        Ok(Box::new(FixtureStream {
            device: device.to_owned(),
            pid,
            pending: AtomicBool::new(true),
            count: self.open_streams.clone(),
        }))
    }
    fn start_hilog(&self, _: &str, _: Option<&str>) -> CoreResult<()> {
        self.streaming.store(true, Ordering::Relaxed);
        Ok(())
    }
    fn drain_hilog(&self) -> Vec<HiLogEntry> {
        if !self.streaming.swap(false, Ordering::Relaxed) {
            return Vec::new();
        }
        [(42, "app log"), (21, "unrelated log")]
            .into_iter()
            .map(|(pid, text)| HiLogEntry {
                timestamp: String::new(),
                pid,
                tid: 0,
                level: Default::default(),
                domain: String::new(),
                tag: String::new(),
                message: text.into(),
                raw: text.into(),
            })
            .collect()
    }
    fn run_identity(&self, device: &str, _: &str, pid: u32) -> Option<u64> {
        (pid == 42).then_some(if device == "phone" { 1 } else { 2 })
    }
    fn stop_run_if_current(
        &self,
        device: &str,
        bundle: &str,
        pid: u32,
        identity: u64,
        cancelled: &AtomicBool,
    ) -> CoreResult<bool> {
        if self.run_identity(device, bundle, pid) != Some(identity)
            || self.resolve_pid(device, bundle)? != Some(pid)
            || cancelled.load(Ordering::Acquire)
        {
            return Ok(false);
        }
        self.force_stop_bundle(device, bundle)?;
        Ok(true)
    }
    fn force_stop_bundle(&self, device: &str, bundle: &str) -> CoreResult<()> {
        if let Some(entered) = self.stop_entered.lock().unwrap().take() {
            let _ = entered.send(());
        }
        if let Some(release) = self.stop_release.lock().unwrap().take() {
            let _ = release.recv();
        }
        if self.fail_stop.swap(false, Ordering::Relaxed) {
            return Err(CoreError::ProcessFailed("offline".into()));
        }
        self.stopped
            .lock()
            .unwrap()
            .push((device.into(), bundle.into()));
        Ok(())
    }
}
impl BuildService for Fixture {
    fn name(&self) -> &'static str {
        "fixture"
    }
    fn sync_project(&self, _: &Path) -> CoreResult<()> {
        unreachable!()
    }
    fn build(&self, _: &Path, target: BuildTarget, signed: bool) -> CoreResult<BuildArtifact> {
        Ok(BuildArtifact {
            target,
            output_path: "entry-signed.hap".into(),
            signed,
        })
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
    seed_plugin_editor();
    state().update(|s| {
        s.project.root = "demo".into();
        s.project.bundle_name = Some("org.example".into());
        s.project.modules = vec![ModuleInfo {
            name: "entry".into(),
            kind: ModuleKind::Entry,
            root: "demo/entry".into(),
            abilities: vec!["EntryAbility".into()],
            targets: Vec::new(),
            device_types: Vec::new(),
        }];
        s.devices = ["phone", "tablet", "another"]
            .into_iter()
            .map(|id| DeviceInfo {
                id: id.into(),
                name: id.into(),
                state: DeviceState::Online,
                is_emulator: false,
            })
            .collect();
        s.selected_device_id = Some("phone".into());
        s.run_devices = Some(vec!["phone".into(), "tablet".into()]);
        s.profiles = RunConfigurations {
            items: vec![RunConfiguration::default()],
            active: 0,
        };
    });
    let _timer = set_interval(Duration::from_millis(20), poll_runtime_streams);
    view()
        .size_full()
        .flex_col()
        .child(
            nsh_base::button()
                .on_press(trigger_run)
                .child(text("Start fixture")),
        )
        .child(
            nsh_base::button()
                .on_press(|| {
                    state().update(|s| {
                        s.selected_device_id = Some("another".into());
                        s.run_devices = None;
                        s.profiles.items[0].deployment = Deployment::LaunchOnly;
                    })
                })
                .child(text("Switch target")),
        )
        .child(
            nsh_base::button()
                .on_press(|| {
                    state().update(|s| {
                        s.profiles.items[0].deployment = Deployment::InstallOnly;
                    })
                })
                .child(text("Only install")),
        )
        .child(text(|| {
            if build_busy() || stopping() {
                "Busy"
            } else if can_stop() && active_bottom_tab() == BottomTab::Run {
                "Run active"
            } else {
                "Not launched"
            }
        }))
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .child(crate::panels::run_output::panel()),
        )
}

#[test]
fn run_console_handles_partial_deploy_stop_retry_and_rerun_without_a_reload_target()
-> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let service = Arc::new(Fixture::default());
    set_app_services(AppServices {
        build: service.clone(),
        device: service.clone(),
        ..original
    });
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    cfg.viewport = nsh_engine::Size::new(px(980.), px(560.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:run-configuration-link")?;
    assert!(ui.screen().layout("id:run-stop")?.is_none());
    ui.wait_for("Start fixture")?;
    ui.press("Start fixture")?;
    ui.wait_for("Run active")?;
    ui.wait_for("[phone] Installed entry")?;
    ui.wait_for("[tablet] Installed entry")?;
    ui.wait_for("[phone] Launched org.example/EntryAbility")?;
    ui.wait_for("app log")?;
    assert!(ui.screen().layout("unrelated log")?.is_none());
    assert!(
        ui.screen()
            .texts()
            .iter()
            .any(|s| s.contains("launch denied"))
    );
    assert_eq!(service.installed.load(Ordering::Relaxed), 2);
    ui.press("id:run-pin")?;
    ui.wait_for("id:run-unpin-1")?;
    ui.press("id:run-tab-2")?;
    ui.wait_for("[tablet] Installed entry")?;
    assert!(!ui.screen().enabled("id:run-stop")?);
    assert!(ui.screen().layout("app log")?.is_none());
    ui.press("id:run-close-2")?;
    ui.wait_for("app log")?;
    ui.press("Switch target")?;
    ui.press("id:run-clear")?;
    ui.wait_for_gone("[phone] Installed entry", Duration::from_secs(1))?;
    service.fail_stop.store(true, Ordering::Relaxed);
    ui.press("id:run-stop")?;
    ui.wait_until("Stop failure", Duration::from_secs(3), |screen| {
        screen.texts().iter().any(|s| s.contains("offline"))
    })?;
    ui.wait_for("Run active")?;
    ui.press("id:run-stop")?;
    ui.wait_for("Not launched")?;
    assert_eq!(
        *service.stopped.lock().unwrap(),
        [("phone".to_owned(), "org.example".to_owned())]
    );
    ui.press("id:run-rerun")?;
    ui.wait_for("Run active")?;
    ui.wait_for("[phone] Launched org.example/EntryAbility")?;
    assert_eq!(service.installed.load(Ordering::Relaxed), 2);
    ui.press("id:run-stop")?;
    ui.wait_for("Not launched")?;
    ui.press("Only install")?;
    ui.press("id:run-rerun")?;
    ui.wait_for("[phone] Installed entry")?;
    ui.wait_for("Not launched")?;
    assert_eq!(service.launches.load(Ordering::Relaxed), 3);
    assert_eq!(service.installed.load(Ordering::Relaxed), 3);
    Ok(())
}

#[test]
fn stop_avoids_a_replaced_process_and_console_history_is_bounded() {
    let service = Fixture::default();
    let cancelled = AtomicBool::new(false);
    for (pid, identity) in [(12, 1), (42, 2), (0, 1)] {
        assert!(
            !service
                .stop_run_if_current("phone", "org.example", pid, identity, &cancelled)
                .unwrap()
        );
    }
    assert!(service.stopped.lock().unwrap().is_empty());
    assert!(
        service
            .stop_run_if_current("phone", "org.example", 42, 1, &cancelled)
            .unwrap()
    );
    assert_eq!(service.stopped.lock().unwrap().len(), 1);
    let mut run = Run::default();
    for i in 0..=MAX_LINES {
        run.append(&i.to_string());
    }
    assert_eq!(run.lines.len(), MAX_LINES);
    assert_eq!(run.lines.front().unwrap().as_str(), "1");
}

#[component]
fn StopHarness() -> impl IntoElement {
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    seed_plugin_editor();
    state().update(|s| {
        s.project.root = "demo".into();
        s.project.bundle_name = Some("org.example".into());
        s.project.modules = vec![ModuleInfo {
            name: "entry".into(),
            kind: ModuleKind::Entry,
            root: "demo/entry".into(),
            abilities: vec!["EntryAbility".into()],
            targets: Vec::new(),
            device_types: Vec::new(),
        }];
        s.devices = ["phone", "tablet", "another"]
            .into_iter()
            .map(|id| DeviceInfo {
                id: id.into(),
                name: id.into(),
                state: DeviceState::Online,
                is_emulator: false,
            })
            .collect();
        s.selected_device_id = Some("phone".into());
        s.run_devices = None;
        s.profiles = RunConfigurations {
            items: vec![RunConfiguration::default()],
            active: 0,
        };
    });
    let _timer = set_interval(Duration::from_millis(20), poll_runtime_streams);
    view()
        .size_full()
        .flex_col()
        .child(crate::workspace::test_run_controls())
        .child(
            nsh_base::button()
                .on_press(trigger_run)
                .child(text("Start stop-fixture")),
        )
        .child(
            nsh_base::button()
                .on_press(|| stop_with_timeout(Duration::from_millis(300)))
                .child(text("Stop with timeout")),
        )
        .child(text(|| if stopping() { "Stopping" } else { "Stop idle" }))
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .child(crate::panels::run_output::panel()),
        )
}

#[test]
fn stop_disables_toolbar_and_config_actions_and_recovers_on_all_paths() -> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let service = Arc::new(Fixture::default());
    set_app_services(AppServices {
        build: service.clone(),
        device: service.clone(),
        ..original
    });
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<StopHarness>());
    cfg.viewport = nsh_engine::Size::new(px(980.), px(560.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("Start stop-fixture")?;
    ui.wait_for("id:toolbar.run")?;
    assert!(ui.screen().layout("id:toolbar.run_stop")?.is_none());

    // Launch app so stop is available in both the toolbar and Run panel.
    ui.press("Start stop-fixture")?;
    ui.wait_for("[phone] Launched org.example/EntryAbility")?;
    ui.wait_for("id:run-stop")?;
    ui.wait_for("id:toolbar.run_stop")?;
    ui.wait_for("Stop idle")?;
    assert!(ui.screen().enabled("id:toolbar.run")?);
    assert!(ui.screen().enabled("id:toolbar.debug")?);
    assert!(ui.screen().enabled("id:toolbar.run_stop")?);

    // Path 1: Delayed normal stop triggered from the top toolbar disables conflicting actions.
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    *service.stop_entered.lock().unwrap() = Some(entered_tx);
    *service.stop_release.lock().unwrap() = Some(release_rx);
    ui.press("id:toolbar.run_stop")?;
    entered_rx
        .recv_timeout(Duration::from_secs(3))
        .map_err(|e| format!("stop did not enter device call: {e}"))?;
    ui.wait_for("Stopping")?;
    assert!(!ui.screen().enabled("id:toolbar.run")?);
    assert!(!ui.screen().enabled("id:toolbar.debug")?);
    assert!(!ui.screen().enabled("id:toolbar.run_stop")?);
    ui.wait_for("label:Stopping app…")?;
    ui.wait_for("label:Run (Stopping app…)")?;
    ui.wait_for("label:Debug (Stopping app…)")?;
    ui.press("id:toolbar.run_config")?;
    ui.wait_for("id:toolbar.run-config.0")?;
    assert!(!ui.screen().enabled("id:toolbar.run-config.0")?);
    assert!(!ui.screen().enabled("id:toolbar.debug-config.0")?);
    ui.press_key("escape")?;
    let _ = release_tx.send(());
    ui.wait_until("Normal stop logged", Duration::from_secs(3), |screen| {
        screen.texts().iter().any(|s| s.contains("aa force-stop"))
    })?;
    ui.wait_for("Stop idle")?;
    assert!(ui.screen().layout("id:toolbar.run_stop")?.is_none());
    assert!(ui.screen().enabled("id:toolbar.run")?);
    assert!(ui.screen().enabled("id:toolbar.debug")?);
    assert_eq!(service.launches.load(Ordering::Relaxed), 1);

    // Path 2: Failed stop restores button availability.
    ui.press("Start stop-fixture")?;
    ui.wait_until("Second launch", Duration::from_secs(3), |_| {
        service.launches.load(Ordering::Relaxed) == 2
    })?;
    ui.wait_for("id:run-stop")?;
    ui.wait_for("Stop idle")?;
    service.fail_stop.store(true, Ordering::Relaxed);
    ui.press("id:run-stop")?;
    ui.wait_until("Stop failure logged", Duration::from_secs(3), |screen| {
        screen.texts().iter().any(|s| s.contains("offline"))
    })?;
    ui.wait_for("Stop idle")?;
    assert!(ui.screen().enabled("id:toolbar.run")?);
    assert!(ui.screen().enabled("id:toolbar.debug")?);

    // Path 3: Timed-out stop restores availability even while the device call is still blocked.
    ui.wait_for("id:run-stop")?;
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    *service.stop_entered.lock().unwrap() = Some(entered_tx);
    *service.stop_release.lock().unwrap() = Some(release_rx);
    ui.press("Stop with timeout")?;
    entered_rx
        .recv_timeout(Duration::from_secs(3))
        .map_err(|e| format!("timed stop did not enter device call: {e}"))?;
    ui.wait_for("Stopping")?;
    ui.wait_until("Timeout logged", Duration::from_secs(3), |screen| {
        screen
            .texts()
            .iter()
            .any(|s| s.contains("Stop timed out; controls restored"))
    })?;
    ui.wait_for("Stop idle")?;
    assert!(ui.screen().enabled("id:toolbar.run")?);
    assert!(ui.screen().enabled("id:toolbar.debug")?);
    // Late completion from the timed-out stop must not revert state.
    drop(release_tx);
    std::thread::sleep(Duration::from_millis(50));
    ui.wait_for("Stop idle")?;
    assert!(ui.screen().enabled("id:toolbar.run")?);
    assert!(ui.screen().enabled("id:toolbar.debug")?);
    assert_eq!(
        ui.screen()
            .texts()
            .iter()
            .filter(|s| s.contains("aa force-stop"))
            .count(),
        0
    );
    Ok(())
}

struct FixtureStream {
    device: String,
    pid: u32,
    pending: AtomicBool,
    count: Arc<AtomicUsize>,
}

impl Drop for FixtureStream {
    fn drop(&mut self) {
        self.count.fetch_sub(1, Ordering::Relaxed);
    }
}

impl open_deveco_core::services::RunLogStream for FixtureStream {
    fn drain(&self) -> CoreResult<Vec<HiLogEntry>> {
        if !self.pending.swap(false, Ordering::Relaxed) {
            return Ok(Vec::new());
        }
        Ok([self.pid, self.pid + 1]
            .into_iter()
            .map(|pid| HiLogEntry {
                timestamp: String::new(),
                pid,
                tid: 0,
                level: Default::default(),
                domain: String::new(),
                tag: String::new(),
                message: String::new(),
                raw: format!("{} PID {pid}", self.device),
            })
            .collect())
    }
}

#[test]
fn device_tabs_own_their_streams_close_and_stop_independently() -> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let service = Arc::new(Fixture::default());
    service.private_logs.store(true, Ordering::Relaxed);
    set_app_services(AppServices {
        build: service.clone(),
        device: service.clone(),
        ..original
    });
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    cfg.viewport = nsh_engine::Size::new(px(760.), px(520.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("Start fixture")?;
    ui.press("Start fixture")?;
    ui.wait_for("Run active")?;
    ui.wait_for("phone PID 42")?;
    assert!(ui.screen().layout("tablet PID 42")?.is_none());
    assert!(ui.screen().layout("phone PID 43")?.is_none());
    ui.press("id:run-tab-2")?;
    ui.wait_for("tablet PID 42")?;
    assert!(ui.screen().layout("phone PID 42")?.is_none());
    ui.press("id:run-close-2")?;
    ui.wait_for("id:run-stop-close")?;
    ui.press("id:run-cancel-close")?;
    ui.wait_for_gone("id:run-stop-close", Duration::from_secs(1))?;
    assert!(service.stopped.lock().unwrap().is_empty());
    ui.press("id:run-close-2")?;
    ui.press("id:run-stop-close")?;
    ui.wait_for("phone PID 42")?;
    ui.wait_until(
        "Only the tablet log was closed",
        Duration::from_secs(2),
        |_| service.open_streams.load(Ordering::Relaxed) == 1,
    )?;
    assert_eq!(
        *service.stopped.lock().unwrap(),
        [("tablet".to_owned(), "org.example".to_owned())]
    );
    assert!(ui.screen().enabled("id:run-stop")?);
    ui.press("id:run-close-1")?;
    ui.press("id:run-detach")?;
    ui.wait_for("id:run-configuration-link")?;
    ui.wait_until("No private streams left", Duration::from_secs(2), |_| {
        service.open_streams.load(Ordering::Relaxed) == 0
    })?;
    assert_eq!(service.stopped.lock().unwrap().len(), 1);
    Ok(())
}

#[test]
fn capped_history_preserves_pins_and_active_targets() {
    let mut sessions = Sessions::default();
    for i in 0..MAX_HISTORY + 10 {
        let id = sessions.add(Run {
            pinned: i == 0,
            launched: i == 1,
            pending: i == 2,
            ..Default::default()
        });
        sessions.active = Some(id);
        sessions.trim();
    }
    assert_eq!(sessions.tabs.len(), MAX_HISTORY + 3);
    assert!(sessions.get(1).unwrap().pinned);
    assert!(sessions.get(2).unwrap().launched);
    assert!(sessions.get(3).unwrap().pending);
    assert!(sessions.get(4).is_none());
    assert_eq!(sessions.selected().unwrap().id, sessions.next);
}

#[component]
fn WebViewLaunchHarness() -> impl IntoElement {
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    seed_plugin_editor();
    state().update(|s| {
        s.project.root = "demo".into();
        s.project.bundle_name = Some("org.example".into());
        s.project.modules = vec![ModuleInfo {
            name: "entry".into(),
            kind: ModuleKind::Entry,
            root: "demo/entry".into(),
            abilities: vec!["EntryAbility".into()],
            targets: Vec::new(),
            device_types: Vec::new(),
        }];
        s.devices = vec![DeviceInfo {
            id: "phone".into(),
            name: "phone".into(),
            state: DeviceState::Online,
            is_emulator: false,
        }];
        s.selected_device_id = Some("phone".into());
        s.run_devices = None;
        s.profiles = RunConfigurations {
            items: vec![RunConfiguration {
                auto_webview: true,
                deployment: Deployment::InstallAndLaunch,
                ..Default::default()
            }],
            active: 0,
        };
    });
    let _timer = set_interval(Duration::from_millis(20), poll_runtime_streams);
    view()
        .size_full()
        .flex_col()
        .child(crate::controls::secondary_button("LaunchApp", trigger_run))
        .child(crate::controls::secondary_button(
            "LaunchOnlyWebViewOn",
            || {
                state().update(|s| {
                    let p = &mut s.profiles.items[0];
                    p.target = BuildTarget::Hap;
                    p.deployment = Deployment::LaunchOnly;
                    p.auto_webview = true;
                })
            },
        ))
        .child(crate::controls::secondary_button(
            "LaunchOnlyWebViewOff",
            || {
                state().update(|s| {
                    let p = &mut s.profiles.items[0];
                    p.target = BuildTarget::Hap;
                    p.deployment = Deployment::LaunchOnly;
                    p.auto_webview = false;
                })
            },
        ))
        .child(crate::controls::secondary_button(
            "HiddenHarLaunchOnly",
            || {
                state().update(|s| {
                    let p = &mut s.profiles.items[0];
                    p.target = BuildTarget::Har;
                    p.deployment = Deployment::LaunchOnly;
                    p.auto_webview = true;
                })
            },
        ))
        .child(crate::controls::secondary_button(
            "InstallOnlyWebViewOn",
            || {
                state().update(|s| {
                    let p = &mut s.profiles.items[0];
                    p.target = BuildTarget::Hap;
                    p.deployment = Deployment::InstallOnly;
                    p.auto_webview = true;
                })
            },
        ))
        .child(text(|| {
            if build_busy() || stopping() {
                "Busy"
            } else if can_stop() && active_bottom_tab() == BottomTab::Run {
                "Run active"
            } else {
                "Not launched"
            }
        }))
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .child(crate::panels::run_output::panel()),
        )
}

#[test]
fn launch_only_forwards_auto_webview_only_when_enabled_and_suppresses_hidden_modes()
-> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let service = Arc::new(Fixture::default());
    set_app_services(AppServices {
        build: service.clone(),
        device: service.clone(),
        ..original
    });
    let mut cfg =
        nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<WebViewLaunchHarness>());
    cfg.viewport = nsh_engine::Size::new(px(980.), px(560.));
    let mut ui = Headless::start(cfg).unwrap();

    ui.wait_for("LaunchApp")?;
    ui.press("LaunchApp")?;
    ui.wait_for("Run active")?;
    assert_eq!(
        service
            .launched_configs
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.auto_webview)
            .collect::<Vec<_>>(),
        [true]
    );
    ui.press("id:run-stop")?;
    ui.wait_for("Not launched")?;

    ui.press("LaunchOnlyWebViewOn")?;
    ui.press("LaunchApp")?;
    ui.wait_for("Run active")?;
    assert_eq!(
        service
            .launched_configs
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.auto_webview)
            .collect::<Vec<_>>(),
        [true, true]
    );
    ui.press("id:run-stop")?;
    ui.wait_for("Not launched")?;

    ui.press("LaunchOnlyWebViewOff")?;
    ui.press("LaunchApp")?;
    ui.wait_for("Run active")?;
    assert_eq!(
        service
            .launched_configs
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.auto_webview)
            .collect::<Vec<_>>(),
        [true, true, false]
    );
    ui.press("id:run-stop")?;
    ui.wait_for("Not launched")?;

    ui.press("HiddenHarLaunchOnly")?;
    ui.press("LaunchApp")?;
    ui.wait_for("Run active")?;
    assert_eq!(
        service
            .launched_configs
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.auto_webview)
            .collect::<Vec<_>>(),
        [true, true, false, false]
    );
    ui.press("id:run-stop")?;
    ui.wait_for("Not launched")?;

    ui.press("InstallOnlyWebViewOn")?;
    ui.press("LaunchApp")?;
    ui.wait_for("[phone] Installed entry")?;
    ui.wait_for("Not launched")?;
    assert_eq!(service.launches.load(Ordering::Relaxed), 4);
    Ok(())
}

#[component]
fn FocusHarness() -> impl IntoElement {
    init_i18n(LanguageOption::En);
    crate::projects::test_scope();
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    seed_plugin_editor();
    state().update(|s| {
        s.project.root = "demo".into();
        s.project.bundle_name = Some("org.example".into());
        s.project.modules = vec![ModuleInfo {
            name: "entry".into(),
            kind: ModuleKind::Entry,
            root: "demo/entry".into(),
            abilities: vec!["EntryAbility".into()],
            targets: Vec::new(),
            device_types: Vec::new(),
        }];
        s.devices = ["phone", "tablet"]
            .into_iter()
            .map(|id| DeviceInfo {
                id: id.into(),
                name: id.into(),
                state: DeviceState::Online,
                is_emulator: false,
            })
            .collect();
        s.selected_device_id = Some("phone".into());
        s.run_devices = Some(vec!["phone".into(), "tablet".into()]);
        s.profiles = RunConfigurations {
            items: vec![RunConfiguration::default()],
            active: 0,
        };
    });
    let _timer = set_interval(Duration::from_millis(20), poll_runtime_streams);
    let configure = move |activate: bool, focus: bool, multi: bool, device: &'static str| {
        state().update(|s| {
            let config = &mut s.profiles.items[0];
            config.activate_output = activate;
            config.focus_output = focus;
            s.selected_device_id = Some(device.into());
            s.run_devices = multi.then(|| vec!["phone".to_owned(), "tablet".to_owned()]);
        });
    };
    view()
        .size_full()
        .flex_col()
        .child(
            nsh_base::button()
                .test_id("focus-launch-show")
                .on_press(move || {
                    configure(true, false, true, "phone");
                    trigger_run();
                })
                .child(text("Show without focus")),
        )
        .child(
            nsh_base::button()
                .test_id("focus-launch-focus")
                .on_press(move || {
                    configure(true, true, true, "phone");
                    trigger_run();
                })
                .child(text("Show and focus")),
        )
        .child(
            nsh_base::button()
                .test_id("focus-launch-hidden")
                .on_press(move || {
                    configure(false, false, true, "phone");
                    trigger_run();
                })
                .child(text("Keep hidden")),
        )
        .child(
            nsh_base::button()
                .test_id("focus-launch-hidden-focus")
                .on_press(move || {
                    configure(false, true, true, "phone");
                    trigger_run();
                })
                .child(text("Hidden but focus")),
        )
        .child(
            nsh_base::button()
                .test_id("focus-launch-failed-show")
                .on_press(move || {
                    configure(true, false, false, "tablet");
                    trigger_run();
                })
                .child(text("Failed without focus")),
        )
        .child(
            nsh_base::button()
                .test_id("focus-launch-failed-focus")
                .on_press(move || {
                    configure(true, true, false, "tablet");
                    trigger_run();
                })
                .child(text("Failed with focus")),
        )
        .child(
            nsh_base::button()
                .test_id("focus-stop")
                .on_press(|| stop_with_timeout(Duration::from_millis(300)))
                .child(text("Stop focus run")),
        )
        .child(
            nsh_base::button()
                .test_id("focus-consume")
                .on_press(|| {
                    if let Some((_, seq)) = crate::store::dock::focus_request() {
                        crate::store::dock::clear_focus_request(seq);
                    }
                })
                .child(text("Consume focus")),
        )
        .child(
            nsh_base::button()
                .test_id("focus-clear")
                .on_press(|| {
                    if let Some((_, seq)) = crate::store::dock::focus_request() {
                        crate::store::dock::clear_focus_request(seq);
                    }
                    super::reset();
                    state().update(|s| {
                        s.hide_tool(crate::store::dock::Tool::Bottom(BottomTab::Run));
                        s.hide_tool(crate::store::dock::Tool::Bottom(BottomTab::BuildOutput));
                    });
                })
                .child(text("Reset focus run")),
        )
        .child(
            text(|| {
                let pending = crate::store::dock::focus_request()
                    .map(|(tool, _)| tool.key())
                    .unwrap_or("none");
                format!(
                    "focus-state run={} visible={} pending={} active={} can_stop={} busy={} stopping={}",
                    super::tabs().len(),
                    BottomTab::Run.visible(),
                    pending,
                    active_bottom_tab() == BottomTab::Run,
                    can_stop(),
                    build_busy(),
                    stopping(),
                )
            })
            .test_id("focus-state"),
        )
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .child(crate::panels::run_output::panel()),
        )
}

#[test]
fn output_activation_matrix_honors_focus_and_hidden_choices() -> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let service = Arc::new(Fixture::default());
    set_app_services(AppServices {
        build: service.clone(),
        device: service.clone(),
        ..original
    });
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FocusHarness>());
    cfg.viewport = nsh_engine::Size::new(px(980.), px(560.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:focus-launch-show")?;

    ui.press("id:focus-launch-show")?;
    ui.wait_until("show without focus", Duration::from_secs(3), |screen| {
        screen.texts().iter().any(|line| {
            line.contains("run=2 visible=true pending=none") && line.contains("busy=false")
        })
    })?;

    ui.press("id:focus-clear")?;
    ui.wait_until("reset", Duration::from_secs(3), |screen| {
        screen
            .texts()
            .iter()
            .any(|line| line.contains("run=0 visible=false pending=none"))
    })?;
    ui.press("id:focus-launch-hidden")?;
    ui.wait_until("hidden choice", Duration::from_secs(3), |screen| {
        screen.texts().iter().any(|line| {
            line.contains("run=2 visible=false pending=none") && line.contains("busy=false")
        })
    })?;

    ui.press("id:focus-clear")?;
    ui.wait_until("reset", Duration::from_secs(3), |screen| {
        screen
            .texts()
            .iter()
            .any(|line| line.contains("run=0 visible=false pending=none"))
    })?;
    ui.press("id:focus-launch-focus")?;
    ui.wait_until("show and focus", Duration::from_secs(3), |screen| {
        screen.texts().iter().any(|line| {
            line.contains("run=2 visible=true pending=tabs.run") && line.contains("busy=false")
        })
    })?;

    ui.press("id:focus-clear")?;
    ui.wait_until("reset", Duration::from_secs(3), |screen| {
        screen
            .texts()
            .iter()
            .any(|line| line.contains("run=0 visible=false pending=none"))
    })?;
    ui.press("id:focus-launch-hidden-focus")?;
    ui.wait_until(
        "focus shows output even with activation off",
        Duration::from_secs(3),
        |screen| {
            screen.texts().iter().any(|line| {
                line.contains("run=2 visible=true pending=tabs.run") && line.contains("busy=false")
            })
        },
    )?;
    Ok(())
}

#[test]
fn async_output_and_failures_do_not_repeatedly_steal_focus() -> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let service = Arc::new(Fixture::default());
    set_app_services(AppServices {
        build: service.clone(),
        device: service.clone(),
        ..original
    });
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FocusHarness>());
    cfg.viewport = nsh_engine::Size::new(px(980.), px(560.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:focus-launch-focus")?;

    ui.press("id:focus-launch-focus")?;
    ui.wait_until("focus requested once", Duration::from_secs(3), |screen| {
        screen.texts().iter().any(|line| {
            line.contains("run=2 visible=true pending=tabs.run") && line.contains("busy=false")
        })
    })?;
    ui.press("id:focus-consume")?;
    ui.wait_until("focus consumed", Duration::from_secs(3), |screen| {
        screen.texts().iter().any(|line| {
            line.contains("run=2 visible=true pending=none active=true")
                && line.contains("busy=false")
        })
    })?;
    service
        .launch_messages
        .lock()
        .unwrap()
        .push("org.example late output".into());
    ui.wait_until(
        "late output keeps editor focus",
        Duration::from_secs(3),
        |screen| {
            screen
                .texts()
                .iter()
                .any(|line| line.contains("late output"))
                && screen.texts().iter().any(|line| {
                    line.contains("run=2 visible=true pending=none active=true")
                        && line.contains("busy=false")
                })
        },
    )?;
    ui.press("id:focus-stop")?;
    ui.wait_until(
        "cancel keeps focus stable",
        Duration::from_secs(3),
        |screen| {
            screen.texts().iter().any(|line| {
                line.contains("run=2 visible=true pending=none active=true can_stop=false")
                    && line.contains("stopping=false")
            })
        },
    )?;

    ui.press("id:focus-clear")?;
    ui.wait_until("reset before failure", Duration::from_secs(3), |screen| {
        screen
            .texts()
            .iter()
            .any(|line| line.contains("run=0 visible=false pending=none"))
    })?;
    ui.press("id:focus-launch-failed-show")?;
    ui.wait_until(
        "failure keeps editor focus",
        Duration::from_secs(3),
        |screen| {
            screen
                .texts()
                .iter()
                .any(|line| line.contains("launch denied"))
                && screen.texts().iter().any(|line| {
                    line.contains("run=1 visible=true pending=none") && line.contains("busy=false")
                })
        },
    )?;

    ui.press("id:focus-clear")?;
    ui.wait_until(
        "reset before focused failure",
        Duration::from_secs(3),
        |screen| {
            screen
                .texts()
                .iter()
                .any(|line| line.contains("run=0 visible=false pending=none"))
        },
    )?;
    ui.press("id:focus-launch-failed-focus")?;
    ui.wait_until(
        "focused failure shows output",
        Duration::from_secs(3),
        |screen| {
            screen
                .texts()
                .iter()
                .any(|line| line.contains("launch denied"))
                && screen.texts().iter().any(|line| {
                    line.contains("run=1 visible=true pending=tabs.run")
                        && line.contains("busy=false")
                })
        },
    )?;
    Ok(())
}

#[component]
fn RunFocusKeyboardHarness() -> impl IntoElement {
    init_i18n(LanguageOption::En);
    crate::projects::test_scope();
    crate::projects::test_focus_scope();
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    seed_plugin_editor();
    crate::workbench::apply_keymap(Default::default());
    crate::workbench::bind(false);
    state().update(|s| {
        s.project.root = "demo".into();
        s.project.bundle_name = Some("org.example".into());
        s.project.modules = vec![ModuleInfo {
            name: "entry".into(),
            kind: ModuleKind::Entry,
            root: "demo/entry".into(),
            abilities: vec!["EntryAbility".into()],
            targets: Vec::new(),
            device_types: Vec::new(),
        }];
        s.devices = ["phone", "tablet"]
            .into_iter()
            .map(|id| DeviceInfo {
                id: id.into(),
                name: id.into(),
                state: DeviceState::Online,
                is_emulator: false,
            })
            .collect();
        s.selected_device_id = Some("phone".into());
        s.run_devices = Some(vec!["phone".into(), "tablet".into()]);
        s.profiles = RunConfigurations {
            items: vec![RunConfiguration::default()],
            active: 0,
        };
    });
    let origin = element_ref();
    let configure = move |focus: bool| {
        state().update(|s| {
            s.profiles.items[0].activate_output = true;
            s.profiles.items[0].focus_output = focus;
        });
    };
    view()
        .size_full()
        .flex_col()
        .child(
            text(|| {
                format!(
                    "run-focus-active={} active-tool={} stopping={} busy={}",
                    can_stop() && active_bottom_tab() == BottomTab::Run,
                    crate::store::dock::active_tool().map_or("none", |tool| tool.key()),
                    stopping(),
                    build_busy(),
                )
            })
            .test_id("run-focus-status"),
        )
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .child(crate::workspace::workspace_shell()),
        )
        .child(
            crate::controls::text_field_with_ref(origin)
                .test_id("run-focus-editor")
                .auto_focus(true),
        )
        .child(
            nsh_base::button()
                .focusable(false)
                .test_id("run-focus-editor-focus")
                .on_press(move || origin.focus())
                .child(text("Focus editor")),
        )
        .child(
            nsh_base::button()
                .focusable(false)
                .test_id("run-focus-launch")
                .on_press(move || {
                    configure(false);
                    trigger_run();
                })
                .child(text("Launch without focus")),
        )
        .child(
            nsh_base::button()
                .focusable(false)
                .test_id("run-focus-launch-focused")
                .on_press(move || {
                    configure(true);
                    trigger_run();
                })
                .child(text("Launch with focus")),
        )
        .child(
            nsh_base::button()
                .focusable(false)
                .test_id("run-focus-stop")
                .on_press(|| stop_with_timeout(Duration::from_millis(300)))
                .child(text("Stop focused run")),
        )
}

#[test]
fn output_focus_moves_keyboard_focus_and_preserves_it_across_async_output_and_cancel()
-> Result<(), String> {
    let original = app_services();
    let _restore = Restore(original.clone());
    let service = Arc::new(Fixture::default());
    set_app_services(AppServices {
        build: service.clone(),
        device: service.clone(),
        ..original
    });
    let mut cfg =
        nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RunFocusKeyboardHarness>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
    cfg.viewport = nsh_engine::Size::new(px(1280.), px(900.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:run-focus-editor")?;
    ui.type_text("id:run-focus-editor", "a")?;
    assert_eq!(ui.screen().input_text("id:run-focus-editor")?, Some("a"));

    // Showing output without Focus tool window keeps keyboard focus in the editor.
    ui.press("id:run-focus-launch")?;
    ui.wait_until(
        "run active without focus",
        Duration::from_secs(3),
        |screen| {
            screen
                .texts()
                .iter()
                .any(|line| line.contains("run-focus-active=true") && line.contains("busy=false"))
        },
    )?;
    ui.press_key("b")?;
    assert_eq!(ui.screen().input_text("id:run-focus-editor")?, Some("ab"));
    ui.press("id:run-focus-stop")?;
    ui.wait_until(
        "cancel keeps editor focus",
        Duration::from_secs(3),
        |screen| {
            screen.texts().iter().any(|line| {
                line.contains("run-focus-active=false")
                    && line.contains("stopping=false")
                    && line.contains("busy=false")
            })
        },
    )?;
    ui.press_key("c")?;
    assert_eq!(ui.screen().input_text("id:run-focus-editor")?, Some("abc"));

    // Focus tool window moves keyboard focus to the output window.
    ui.press("id:run-focus-launch-focused")?;
    ui.wait_until("output window focused", Duration::from_secs(3), |screen| {
        screen.texts().iter().any(|line| {
            line.contains("run-focus-active=true")
                && line.contains("active-tool=tabs.run")
                && line.contains("busy=false")
        })
    })?;
    ui.press_key("d")?;
    assert_eq!(ui.screen().input_text("id:run-focus-editor")?, Some("abc"));

    // Returning to the editor and appending async output must not steal focus back.
    ui.press("id:run-focus-editor-focus")?;
    ui.press_key("e")?;
    assert_eq!(ui.screen().input_text("id:run-focus-editor")?, Some("abce"));
    service
        .launch_messages
        .lock()
        .unwrap()
        .push("org.example late focus output".into());
    ui.wait_until("late output arrived", Duration::from_secs(3), |screen| {
        screen
            .texts()
            .iter()
            .any(|line| line.contains("late focus output"))
    })?;
    ui.press_key("f")?;
    assert_eq!(
        ui.screen().input_text("id:run-focus-editor")?,
        Some("abcef")
    );

    // Cancel while the output window owns focus keeps that focus instead of dropping it.
    ui.press("id:run-focus-stop")?;
    ui.wait_until("stop output run", Duration::from_secs(3), |screen| {
        screen.texts().iter().any(|line| {
            line.contains("run-focus-active=false")
                && line.contains("stopping=false")
                && line.contains("busy=false")
        })
    })?;
    ui.press("id:run-focus-launch-focused")?;
    ui.wait_until(
        "output window focused again",
        Duration::from_secs(3),
        |screen| {
            screen.texts().iter().any(|line| {
                line.contains("run-focus-active=true")
                    && line.contains("active-tool=tabs.run")
                    && line.contains("busy=false")
            })
        },
    )?;
    ui.press("id:run-focus-stop")?;
    ui.wait_until(
        "cancel preserves output focus",
        Duration::from_secs(3),
        |screen| {
            screen.texts().iter().any(|line| {
                line.contains("run-focus-active=false")
                    && line.contains("active-tool=tabs.run")
                    && line.contains("stopping=false")
                    && line.contains("busy=false")
            })
        },
    )?;
    ui.press_key("g")?;
    assert_eq!(
        ui.screen().input_text("id:run-focus-editor")?,
        Some("abcef")
    );
    Ok(())
}
