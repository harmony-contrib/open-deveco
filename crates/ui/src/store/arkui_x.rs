//! Per-project cross-platform configuration, device discovery and deployment.
use super::*;
use open_deveco_core::{
    BuildTarget, ModuleKind, RunConfiguration, ScaffoldResult,
    arkui_x::{ArkUiXHealth, ArkUiXRun, ArkUiXTarget, ArkUiXToolchainSettings},
};
use std::{
    path::Path,
    sync::mpsc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

// Signal updates can clone the state. Only cancel when its last owner goes away.
struct Pending(Arc<AtomicBool>);
impl Drop for Pending {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[derive(Clone, Default)]
struct Scan {
    active: Option<Arc<Pending>>,
    settings: Option<ArkUiXToolchainSettings>,
    result: Option<ArkUiXHealth>,
    error: String,
}

fn scan() -> Signal<Scan> {
    crate::projects::local()
}

pub(crate) fn open_settings() {
    select_settings_page(SettingsPage::ArkUiX);
}

pub(crate) fn ready() -> bool {
    scan().with(|s| {
        s.result.as_ref().is_some_and(|h| h.sdk && h.ace)
            && state().with(|w| s.settings.as_ref() == Some(&w.toolchain.arkui_x))
    })
}

pub(crate) fn probe() {
    probe_tools(state().with_untracked(|w| w.toolchain.arkui_x.clone()));
}

pub(crate) fn draft() -> ArkUiXToolchainSettings {
    state().with(|w| w.toolchain_draft.arkui_x.clone())
}

pub(crate) fn edit(update: impl FnOnce(&mut ArkUiXToolchainSettings)) {
    state().update(|w| update(&mut w.toolchain_draft.arkui_x));
}

pub(crate) fn probing() -> bool {
    scan().with(|s| s.active.is_some())
}

pub(crate) fn health() -> Option<ArkUiXHealth> {
    health_for(&draft())
}

// Versions depend only on the SDK location. The rest of the health
// report still requires an exact match of all tools before it can be used.
pub(crate) fn sdk_health() -> Option<ArkUiXHealth> {
    let sdk = draft().sdk_path;
    scan().with(|s| {
        let settings = s.settings.as_ref()?;
        (settings.sdk_path == sdk)
            .then(|| s.result.clone())
            .flatten()
    })
}

pub(crate) fn health_for(settings: &ArkUiXToolchainSettings) -> Option<ArkUiXHealth> {
    scan().with(|s| {
        if s.settings.as_ref() == Some(settings) {
            s.result.clone()
        } else {
            None
        }
    })
}

pub(crate) fn failure() -> String {
    scan().with(|s| s.error.clone())
}

pub(crate) fn probe_tools(settings: ArkUiXToolchainSettings) {
    let cancel = Arc::new(AtomicBool::new(false));
    let token = cancel.clone();
    scan().set(Scan {
        active: Some(Arc::new(Pending(cancel.clone()))),
        settings: Some(settings.clone()),
        result: None,
        error: String::new(),
    });
    let project = app_services().project;
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let result = blocking(move || project.arkui_x_health(&settings, &token))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            if cancel.load(Ordering::Acquire) {
                return;
            }
            scan().update(|s| {
                s.active = None;
                match result {
                    Ok(h) => s.result = Some(h),
                    Err(e) => s.error = e,
                }
            });
        })
    });
}

fn targets_for(info: Option<&open_deveco_core::ArkUiXInfo>) -> Vec<BuildTarget> {
    let mut all = BuildTarget::ALL.to_vec();
    if let Some(info) = info {
        all.extend(
            ArkUiXTarget::ALL
                .into_iter()
                .filter(|t| {
                    if t.is_android() {
                        info.android.is_some()
                    } else {
                        info.ios.is_some()
                    }
                })
                .map(BuildTarget::ArkUiX),
        );
    }
    all
}

pub(crate) fn targets() -> Vec<BuildTarget> {
    state().with(|s| targets_for(s.project.arkui_x.as_ref()))
}

pub(crate) fn label(target: BuildTarget) -> String {
    match target {
        BuildTarget::ArkUiX(cross) => nsh_core::t!(match cross {
            ArkUiXTarget::AndroidApk => "cross.apk",
            ArkUiXTarget::AndroidAab => "cross.aab",
            ArkUiXTarget::IosSimulator => "cross.simulator",
            ArkUiXTarget::IosDevice => "cross.device",
            ArkUiXTarget::IosFramework => "cross.framework",
        }),
        _ => target.as_str().to_uppercase(),
    }
}

pub(crate) fn eligible(path: &Path) -> Option<String> {
    state().with_untracked(|s| {
        let m = s.project.modules.iter().find(|m| m.root == path)?;
        match (m.kind, s.project.arkui_x.is_some()) {
            (ModuleKind::Entry, false)
            | (ModuleKind::Feature, _)
            | (ModuleKind::Hsp | ModuleKind::Har, true) => Some(m.name.clone()),
            _ => None,
        }
    })
}

#[derive(Default)]
struct Converting(bool);

fn conversion() -> Signal<Converting> {
    crate::projects::local()
}

pub(crate) fn converting() -> bool {
    conversion().with(|s| s.0) || build_busy()
}

pub(crate) fn has_bridge() -> bool {
    state().with_untracked(|s| s.project.arkui_x.is_some())
}

pub(crate) fn convert(module: String, android: bool, ios: bool) {
    if converting() {
        return;
    }
    if state().with_untracked(|s| s.files.iter().any(|f| f.dirty)) {
        notices::post(
            notices::Level::Warning,
            nsh_core::t!("scaffold.save_first"),
            None,
        );
        return;
    }
    let root = current_project_root();
    let tools = current_toolchain().arkui_x;
    let project = app_services().project;
    let (id, task) = tasks::start_remote("cross.convert", &root);
    conversion().set(Converting(true));
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let path = root.clone();
            let result = blocking(move || {
                let platforms = open_deveco_core::arkui_x::ArkUiXPlatforms {
                    android,
                    ios,
                    library: false,
                };
                project.convert_arkui_x_for(&path, &module, &platforms, &tools, task.flag())?;
                project.detect_project(&path)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r.map_err(|e| e.to_string()));
            tasks::finish(id);
            conversion().set(Converting(false));
            if root != current_project_root() {
                return;
            }
            match result {
                Err(e) => notices::post(notices::Level::Error, e, Some(notices::Action::ArkUiX)),
                Ok(project) => {
                    let file = project
                        .arkui_x
                        .as_ref()
                        .and_then(|x| x.config.clone())
                        .unwrap_or_default();
                    scaffold::integrate(
                        ScaffoldResult {
                            project,
                            file,
                            changed_files: vec![
                                root.join("hvigorfile.ts"),
                                root.join("build-profile.json5"),
                            ],
                        },
                        None,
                    );
                    notices::post(
                        notices::Level::Success,
                        nsh_core::t!("cross.converted"),
                        None,
                    )
                }
            }
        })
    });
}

#[derive(Clone, Default)]
struct Devices {
    active: Option<Arc<Pending>>,
    key: Option<(std::path::PathBuf, ArkUiXTarget, ArkUiXToolchainSettings)>,
    list: Vec<DeviceInfo>,
    selected: Option<String>,
    error: String,
}

fn devices() -> Signal<Devices> {
    crate::projects::local()
}
pub(crate) fn active() -> Option<ArkUiXTarget> {
    match active_target() {
        BuildTarget::ArkUiX(t) => Some(t),
        _ => None,
    }
}
pub(crate) fn allows_run() -> bool {
    !running() && active().is_none_or(|t| t.can_run())
}
pub(crate) fn allows_debug() -> bool {
    !running() && active().is_none()
}
pub(crate) fn refresh(target: ArkUiXTarget) {
    let key = (current_project_root(), target, current_toolchain().arkui_x);
    let old =
        devices().with_untracked(|s| s.selected.clone().filter(|_| s.key.as_ref() == Some(&key)));
    let cancel = Arc::new(AtomicBool::new(false));
    let token = cancel.clone();
    let tools = key.2.clone();
    devices().set(Devices {
        active: target.can_run().then(|| Arc::new(Pending(cancel.clone()))),
        key: Some(key),
        list: vec![],
        selected: None,
        error: String::new(),
    });
    if !target.can_run() {
        return;
    }
    let services = app_services();
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let result = blocking(move || {
                let resolved = services.project.arkui_x_health(&tools, &token)?.tools;
                services.device.arkui_x_devices(target, &resolved, &token)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r.map_err(|e| e.to_string()));
            if cancel.load(Ordering::Acquire) {
                return;
            }
            devices().update(|s| {
                s.active = None;
                match result {
                    Ok(mut list) => {
                        list.retain(|d| d.state == DeviceState::Online);
                        s.selected = old
                            .filter(|id| list.iter().any(|d| d.id == *id))
                            .or_else(|| list.first().map(|d| d.id.clone()));
                        s.list = list;
                    }
                    Err(e) => s.error = e,
                }
            });
        })
    });
}

pub(crate) fn choices() -> Vec<DeviceInfo> {
    devices().with(|s| s.list.clone())
}
pub(crate) fn select(id: &str) {
    devices().update(|s| {
        if s.list.iter().any(|d| d.id == id) {
            s.selected = Some(id.into());
        }
    })
}
pub(crate) fn selected() -> Option<String> {
    devices().with(|s| s.selected.clone())
}
pub(crate) fn device_label() -> SharedString {
    devices().with(|s| {
        if let Some(d) = s.list.iter().find(|d| Some(&d.id) == s.selected.as_ref()) {
            return d.name.clone().into();
        }
        nsh_core::t!(if s.active.is_some() {
            "cross.checking"
        } else if !s.error.is_empty() {
            "cross.unavailable"
        } else if active().is_some_and(|t| !t.can_run()) {
            "cross.build_only"
        } else {
            "cross.empty"
        })
        .into()
    })
}
pub(crate) fn device_error() -> String {
    devices().with(|d| d.error.clone())
}

pub(super) fn build(
    services: &open_deveco_core::AppServices,
    req: &mut open_deveco_core::BuildRequest,
    token: &execution::Cancellation,
) -> open_deveco_core::CoreResult<BuildReport> {
    token.check()?;
    req.toolchain.arkui_x = services
        .project
        .arkui_x_health(&req.toolchain.arkui_x, token.flag())?
        .tools;
    token.check()?;
    services.build.run_build(req)
}

pub(super) fn run(
    mut req: open_deveco_core::BuildRequest,
    config: RunConfiguration,
    target: ArkUiXTarget,
    debug: bool,
) {
    let key = (
        req.workspace_root.clone(),
        target,
        req.toolchain.arkui_x.clone(),
    );
    let device =
        devices().with_untracked(|d| d.selected.clone().filter(|_| d.key.as_ref() == Some(&key)));
    let problem = if debug {
        Some("cross.run_only")
    } else if !target.can_run() {
        Some("cross.build_only")
    } else if !targets().contains(&config.target) {
        Some("cross.no_bridge")
    } else if device.is_none() {
        Some("cross.no_devices")
    } else {
        None
    };
    if let Some(key) = problem {
        let mut message = nsh_core::t!(key);
        if key == "cross.no_devices" && !device_error().is_empty() {
            message.push_str(&format!(" · {}", device_error()));
        }
        notices::post(
            notices::Level::Warning,
            message.clone(),
            Some(notices::Action::ArkUiX),
        );
        state().update(|s| {
            s.status_message = StatusText::Custom(message.clone().into());
            run_output::rejected(s, &config, &message);
        });
        return;
    }
    let Some(device_id) = device else { return };
    if target == ArkUiXTarget::IosDevice {
        req.sign = true;
    }
    let services = app_services();
    let (job, tx) = execution::Job::channel(Activity::Run);
    let token = job.token();
    let summary = label(config.target);
    let module = req.module_name.clone();
    let _events = run_output::begin(
        &config.name,
        &summary,
        &device_id,
        config.activate_output,
        false,
    );
    state().update(|s| {
        s.job = Some(job);
        s.reload = None;
        build_output::begin(s, None, config.activate_output);
        s.status_message =
            StatusText::Custom(format!("{} {summary}", nsh_core::t!("status.building")).into());
    });
    let pending = nsh_core::t!("cross.deploying");
    let missing = nsh_core::t!("cross.no_artifact");
    crate::plugins::build_started("run");
    std::thread::spawn(move || {
        let report = build(&services, &mut req, &token).map_err(|e| e.to_string());
        let deploy_note = report.as_ref().ok().filter(|r| r.success).map(|r| {
            if r.artifact
                .as_ref()
                .is_some_and(|a| a.target == config.target)
            {
                Ok(pending)
            } else {
                Err(missing)
            }
        });
        let _ = tx.send(BuildJobOutcome {
            kind: BuildJobKind::Run {
                additional: Vec::new(),
                request: req,
                profile: config.name,
                device_id,
                bundle_name: summary,
                ability_name: module,
                launch_pid: None,
            },
            report,
            deploy_note,
            started_hilog: false,
            debug_session: None,
        });
    });
}

enum StreamEvent {
    Line(String),
    End(Result<(), String>),
}
struct Stream {
    cancel: Arc<AtomicBool>,
    messages: Receiver<StreamEvent>,
}
impl Drop for Stream {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
fn stream() -> Signal<Option<Stream>> {
    crate::projects::local()
}
pub(super) fn reset() {
    stream().set(None);
    devices().set(Devices::default());
}
pub(crate) fn running() -> bool {
    stream().with(Option::is_some)
}
pub(crate) fn stop() {
    stream().with_untracked(|s| {
        if let Some(s) = s {
            s.cancel.store(true, Ordering::Release)
        }
    });
}

pub(super) fn deployment(outcome: &BuildJobOutcome) -> Option<ArkUiXRun> {
    let BuildJobKind::Run {
        request, device_id, ..
    } = &outcome.kind
    else {
        return None;
    };
    let BuildTarget::ArkUiX(target) = request.target? else {
        return None;
    };
    let report = outcome.report.as_ref().ok()?;
    let artifact = report.artifact.as_ref()?;
    if !report.success
        || request.target != Some(artifact.target)
        || !target.can_run()
        || !matches!(outcome.deploy_note, Some(Ok(_)))
    {
        return None;
    }
    Some(ArkUiXRun {
        device_id: device_id.clone(),
        target,
        tools: request.toolchain.arkui_x.clone(),
        artifact: artifact.output_path.clone(),
    })
}

pub(super) fn launch(run: ArkUiXRun) {
    let cancel = Arc::new(AtomicBool::new(false));
    let token = cancel.clone();
    let (tx, messages) = std::sync::mpsc::sync_channel(256);
    let device = app_services().device;
    stream().set(Some(Stream { cancel, messages }));
    std::thread::spawn(move || {
        let id = run.device_id.clone();
        let result = device
            .run_arkui_x(&run, &token, &mut |line| {
                if tx
                    .send(StreamEvent::Line(format!("[{id}] {line}")))
                    .is_err()
                {
                    token.store(true, Ordering::Release);
                }
            })
            .map_err(|e| e.to_string());
        let _ = tx.send(StreamEvent::End(result));
    });
}

pub(super) fn poll() {
    let mut lines = Vec::new();
    let mut done = None;
    stream().with_untracked(|s| {
        if let Some(s) = s {
            for _ in 0..256 {
                match s.messages.try_recv() {
                    Ok(StreamEvent::Line(v)) => lines.push(v),
                    Ok(StreamEvent::End(result)) => {
                        done = Some(result);
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        done = Some(Err(nsh_core::t!("status.task_lost")));
                        break;
                    }
                }
            }
        }
    });
    if let Some(result) = done {
        stream().set(None);
        let message = match result {
            Ok(()) => nsh_core::t!("debugger.stopped"),
            Err(e) => {
                notices::post(
                    notices::Level::Error,
                    e.clone(),
                    Some(notices::Action::ArkUiX),
                );
                e
            }
        };
        lines.push(message.clone());
        set_status_custom(message);
    }
    if !lines.is_empty() {
        run_output::append_cross(lines);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{ArkUiXInfo, BuildArtifact, BuildRequest};

    #[test]
    fn targets_follow_the_bridges_without_changing_native_defaults() {
        assert_eq!(targets_for(None), BuildTarget::ALL);
        let mut info = ArkUiXInfo {
            bridge: Some(".arkui-x".into()),
            config: None,
            android: Some("android".into()),
            ios: None,
        };
        let cross = |info: &ArkUiXInfo| {
            targets_for(Some(info))
                .into_iter()
                .filter_map(|t| match t {
                    BuildTarget::ArkUiX(x) => Some(x),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            cross(&info),
            [ArkUiXTarget::AndroidApk, ArkUiXTarget::AndroidAab]
        );
        info.ios = Some("ios".into());
        assert_eq!(cross(&info), ArkUiXTarget::ALL);
        info.android = None;
        assert!(cross(&info).iter().all(|v| !v.is_android()));
    }

    #[test]
    fn deployment_requires_the_requested_runnable_artifact_and_success() {
        let apk = BuildTarget::ArkUiX(ArkUiXTarget::AndroidApk);
        let mut outcome = BuildJobOutcome {
            kind: BuildJobKind::Run {
                additional: Vec::new(),
                request: BuildRequest {
                    target: Some(apk),
                    ..Default::default()
                },
                profile: "debug".into(),
                device_id: "device".into(),
                bundle_name: "example".into(),
                ability_name: "entry".into(),
                launch_pid: None,
            },
            report: Ok(BuildReport {
                success: true,
                artifact: Some(BuildArtifact {
                    target: apk,
                    output_path: "app.apk".into(),
                    signed: false,
                }),
                ..Default::default()
            }),
            deploy_note: Some(Ok(String::new())),
            started_hilog: false,
            debug_session: None,
        };
        assert_eq!(deployment(&outcome).unwrap().device_id, "device");
        outcome.deploy_note = None;
        assert!(deployment(&outcome).is_none());
        outcome.deploy_note = Some(Ok(String::new()));
        outcome.report.as_mut().unwrap().success = false;
        assert!(deployment(&outcome).is_none());
        outcome.report.as_mut().unwrap().success = true;
        let aab = BuildTarget::ArkUiX(ArkUiXTarget::AndroidAab);
        outcome
            .report
            .as_mut()
            .unwrap()
            .artifact
            .as_mut()
            .unwrap()
            .target = aab;
        assert!(deployment(&outcome).is_none());
        if let BuildJobKind::Run { request, .. } = &mut outcome.kind {
            request.target = Some(aab);
        }
        assert!(deployment(&outcome).is_none());
        outcome.report.as_mut().unwrap().artifact = None;
        assert!(deployment(&outcome).is_none());
    }

    #[test]
    fn dropping_the_last_cross_platform_scan_requests_cancellation() {
        let flag = Arc::new(AtomicBool::new(false));
        let scan = Scan {
            active: Some(Arc::new(Pending(flag.clone()))),
            ..Default::default()
        };
        let previous = scan.clone();
        drop(scan);
        assert!(!flag.load(Ordering::Acquire));
        drop(previous);
        assert!(flag.load(Ordering::Acquire));
    }
}
