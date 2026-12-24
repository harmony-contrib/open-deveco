//! Cloud Testing orchestration. Preflight is read-only; starting requires a
//! confirmation issued by a ready preflight and builds the APP package first.
use super::HypiumRunner;
use open_deveco_core::{
    BuildMode, BuildRequest, BuildTarget, BuildTask, CloudTestConfirmation, CloudTestPreflight,
    CloudTestRequest, CloudTestState, CloudTestSubmission, CloudTestTask,
    CloudTestUnavailableReason, CoreError, CoreResult, ProjectInfo, cloud::CloudTestProvider,
};
use std::sync::atomic::{AtomicBool, Ordering};

fn cancelled() -> CoreError {
    CoreError::InvalidInput("Cloud testing cancelled".into())
}

fn provider(runner: &HypiumRunner) -> Option<&dyn CloudTestProvider> {
    runner
        .build
        .cloud_runtime()
        .and_then(|runtime| runtime.cloud_test_provider())
}

pub(super) fn preflight(
    runner: &HypiumRunner,
    project: &ProjectInfo,
    request: &CloudTestRequest,
    cancel: &AtomicBool,
) -> CoreResult<CloudTestPreflight> {
    if cancel.load(Ordering::Acquire) {
        return Err(cancelled());
    }
    let base = CloudTestPreflight::evaluate(project, request, None)?;
    if !matches!(
        &base.state,
        CloudTestState::Unavailable(CloudTestUnavailableReason::NotConfigured)
    ) {
        return Ok(base);
    }
    let Some(provider) = provider(runner) else {
        return Ok(base);
    };
    let access = provider.cloud_test_access(&base.scope.bundle, cancel)?;
    CloudTestPreflight::evaluate(project, request, Some(access))
}

/// Read-only remote real-device catalog for AppAnalyzer. A host without a
/// provider reports unconfigured instead of inventing a selectable target.
pub(super) fn remote_device_state(
    runner: &HypiumRunner,
    bundle: &str,
    cancel: &AtomicBool,
) -> CoreResult<CloudTestState> {
    if cancel.load(Ordering::Acquire) {
        return Err(cancelled());
    }
    let Some(provider) = provider(runner) else {
        return Ok(CloudTestState::Unavailable(
            CloudTestUnavailableReason::NotConfigured,
        ));
    };
    provider.cloud_test_access(bundle, cancel)
}

pub(super) fn sign_in(runner: &HypiumRunner, cancel: &AtomicBool) -> CoreResult<String> {
    let provider = provider(runner).ok_or(CoreError::NotImplemented("cloud testing"))?;
    let account = provider.cloud_test_sign_in(cancel)?;
    if account.trim().is_empty() {
        return Err(CoreError::ProcessFailed(
            "Cloud test sign-in returned no account".into(),
        ));
    }
    Ok(account)
}

pub(super) fn start(
    runner: &HypiumRunner,
    project: &ProjectInfo,
    request: &CloudTestRequest,
    confirmation: &CloudTestConfirmation,
    cancel: &AtomicBool,
) -> CoreResult<CloudTestTask> {
    if cancel.load(Ordering::Acquire) {
        return Err(cancelled());
    }
    let preflight = preflight(runner, project, request, cancel)?;
    let CloudTestState::Ready { app, devices, .. } = &preflight.state else {
        return Err(CoreError::InvalidInput("Cloud testing is not ready".into()));
    };
    if !confirmation.authorizes(request, &preflight.scope) {
        return Err(CoreError::InvalidInput(
            "Cloud testing confirmation does not match the current scope".into(),
        ));
    }
    let app = app.clone();
    let devices = devices.clone();
    let scope = preflight.scope;
    if cancel.load(Ordering::Acquire) {
        return Err(cancelled());
    }
    let workspace_root = if project.root.as_os_str().is_empty() {
        request.project_root.clone()
    } else {
        project.root.clone()
    };
    let module_root = project
        .modules
        .iter()
        .find(|module| module.name == scope.module)
        .map(|module| module.root.clone())
        .filter(|root| !root.as_os_str().is_empty())
        .or_else(|| {
            (!request.module_root.as_os_str().is_empty()).then(|| request.module_root.clone())
        });
    let build_request = BuildRequest {
        workspace_root,
        module_root,
        module_name: scope.module.clone(),
        product_name: scope.product.clone(),
        target_name: scope.target.clone(),
        target: Some(BuildTarget::App),
        task: BuildTask::Build,
        build_mode: BuildMode::from(scope.build_mode.as_str()),
        sign: true,
        toolchain: request.toolchain.clone(),
        ..Default::default()
    };
    let report = runner.build.run_build(&build_request)?;
    if cancel.load(Ordering::Acquire) {
        return Err(cancelled());
    }
    if !report.success {
        return Err(CoreError::ProcessFailed(
            "Cloud testing build failed".into(),
        ));
    }
    let artifact = report.artifact.ok_or_else(|| {
        CoreError::ProcessFailed("Cloud testing build produced no package".into())
    })?;
    if artifact.target != BuildTarget::App
        || artifact
            .output_path
            .extension()
            .is_none_or(|ext| ext != "app")
        || !artifact.output_path.is_file()
    {
        return Err(CoreError::ProcessFailed(
            "Cloud testing build did not produce an APP package".into(),
        ));
    }
    let provider = provider(runner).ok_or(CoreError::NotImplemented("cloud testing"))?;
    let submission = CloudTestSubmission {
        bundle: scope.bundle.clone(),
        product: scope.product.clone(),
        module: scope.module.clone(),
        build_mode: scope.build_mode.clone(),
        package: artifact.output_path.clone(),
        categories: scope.categories.clone(),
        device_ids: devices.iter().map(|device| device.id.clone()).collect(),
    };
    let result = provider.cloud_test_submit(&app, &submission, cancel)?;
    if result.id.trim().is_empty() {
        return Err(CoreError::ProcessFailed("Cloud test task has no id".into()));
    }
    Ok(CloudTestTask {
        id: result.id,
        app_id: app.id,
        app_name: app.name,
        bundle: scope.bundle,
        product: scope.product,
        module: scope.module,
        build_mode: scope.build_mode,
        package: artifact.output_path,
        categories: scope.categories,
        devices,
        status: result.status,
        message: result.message,
    })
}

pub(super) fn status(
    runner: &HypiumRunner,
    _project: &ProjectInfo,
    task: &CloudTestTask,
    cancel: &AtomicBool,
) -> CoreResult<CloudTestTask> {
    let provider = provider(runner).ok_or(CoreError::NotImplemented("cloud testing"))?;
    let app = open_deveco_core::cloud::App {
        id: task.app_id.clone(),
        name: task.app_name.clone(),
        bundle: task.bundle.clone(),
    };
    let result = provider.cloud_test_status(&app, &task.id, cancel)?;
    if result.id != task.id {
        return Err(CoreError::ProcessFailed(
            "Cloud test task id mismatch".into(),
        ));
    }
    let mut updated = task.clone();
    updated.status = result.status;
    updated.message = result.message;
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{
        AppAnalyzerCategory, BuildArtifact, BuildReport, BuildService, CloudTestDevice,
        CloudTestPermissionIssue, CloudTestProviderTask, CloudTestTaskStatus, DapService,
        DebugSessionConfig, DebugSessionHandle, DeviceInfo, DeviceService, ModuleInfo, ModuleKind,
        ModuleTargetInfo, ProductInfo, ToolchainSettings,
        cloud::{Agc, CloudRuntime, Inspector, Invocation},
    };
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::{Arc, Mutex, atomic::AtomicUsize},
    };

    struct Host {
        enabled: bool,
        access: Mutex<Option<CloudTestState>>,
        signed_in: Mutex<Option<CloudTestState>>,
        package: PathBuf,
        build_calls: AtomicUsize,
        submit_calls: AtomicUsize,
        status_calls: AtomicUsize,
        sign_in_calls: AtomicUsize,
    }

    impl Host {
        fn new(enabled: bool, access: Option<CloudTestState>, package: PathBuf) -> Self {
            Self {
                enabled,
                access: Mutex::new(access),
                signed_in: Mutex::new(None),
                package,
                build_calls: AtomicUsize::new(0),
                submit_calls: AtomicUsize::new(0),
                status_calls: AtomicUsize::new(0),
                sign_in_calls: AtomicUsize::new(0),
            }
        }
        fn set_access(&self, value: Option<CloudTestState>) {
            *self.access.lock().unwrap() = value;
        }
    }

    impl BuildService for Host {
        fn name(&self) -> &'static str {
            "cloud-test-host"
        }
        fn sync_project(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn build(&self, _: &Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
            unreachable!()
        }
        fn cloud_runtime(&self) -> Option<&dyn CloudRuntime> {
            Some(self)
        }
        fn run_build(&self, request: &BuildRequest) -> CoreResult<BuildReport> {
            self.build_calls.fetch_add(1, Ordering::SeqCst);
            assert_eq!(request.target, Some(BuildTarget::App));
            assert_eq!(request.product_name, "default");
            assert_eq!(request.build_mode, BuildMode::Debug);
            assert!(request.sign);
            Ok(BuildReport {
                success: true,
                artifact: Some(BuildArtifact {
                    target: BuildTarget::App,
                    output_path: self.package.clone(),
                    signed: true,
                }),
                ..Default::default()
            })
        }
    }

    impl CloudRuntime for Host {
        fn invoke(
            &self,
            _: &Invocation,
            _: Arc<AtomicBool>,
            _: &mut dyn FnMut(Inspector) -> CoreResult<()>,
        ) -> CoreResult<String> {
            unreachable!()
        }
        fn provider(&self) -> Option<&dyn Agc> {
            None
        }
        fn cloud_test_provider(&self) -> Option<&dyn CloudTestProvider> {
            self.enabled.then_some(self as &dyn CloudTestProvider)
        }
    }

    impl CloudTestProvider for Host {
        fn cloud_test_access(&self, _: &str, _: &AtomicBool) -> CoreResult<CloudTestState> {
            self.access
                .lock()
                .unwrap()
                .clone()
                .ok_or(CoreError::NotImplemented("cloud testing"))
        }
        fn cloud_test_sign_in(&self, _: &AtomicBool) -> CoreResult<String> {
            self.sign_in_calls.fetch_add(1, Ordering::SeqCst);
            let next = self.signed_in.lock().unwrap().clone();
            if next.is_some() {
                *self.access.lock().unwrap() = next;
            }
            Ok("Dev".into())
        }
        fn cloud_test_submit(
            &self,
            _: &open_deveco_core::cloud::App,
            request: &CloudTestSubmission,
            _: &AtomicBool,
        ) -> CoreResult<CloudTestProviderTask> {
            self.submit_calls.fetch_add(1, Ordering::SeqCst);
            assert!(request.package.is_file());
            assert_eq!(request.device_ids, vec!["cloud-1".to_owned()]);
            Ok(CloudTestProviderTask {
                id: "task-1".into(),
                status: CloudTestTaskStatus::Queued,
                message: String::new(),
            })
        }
        fn cloud_test_status(
            &self,
            _: &open_deveco_core::cloud::App,
            task_id: &str,
            _: &AtomicBool,
        ) -> CoreResult<CloudTestProviderTask> {
            self.status_calls.fetch_add(1, Ordering::SeqCst);
            Ok(CloudTestProviderTask {
                id: task_id.to_owned(),
                status: CloudTestTaskStatus::Running,
                message: "running".into(),
            })
        }
    }

    struct Device;
    impl DeviceService for Device {
        fn name(&self) -> &'static str {
            "cloud-test-device"
        }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            Ok(vec![])
        }
        fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
            unreachable!()
        }
    }

    struct Dap;
    impl DapService for Dap {
        fn name(&self) -> &'static str {
            "cloud-test-dap"
        }
        fn start_session(&self, _: DebugSessionConfig) -> CoreResult<DebugSessionHandle> {
            unreachable!()
        }
        fn stop_session(&self, _: &DebugSessionHandle) -> CoreResult<()> {
            unreachable!()
        }
    }

    fn device() -> CloudTestDevice {
        CloudTestDevice {
            id: "cloud-1".into(),
            name: "Cloud Mate".into(),
            api: Some(23),
            device_type: "phone".into(),
        }
    }

    fn ready() -> CloudTestState {
        CloudTestState::Ready {
            account: "Dev".into(),
            app: open_deveco_core::cloud::App {
                id: "app-1".into(),
                name: "Demo".into(),
                bundle: "org.demo".into(),
            },
            devices: vec![device()],
        }
    }

    fn fixture(compatible_sdk: &str) -> (tempfile::TempDir, ProjectInfo, CloudTestRequest) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let package = root.join("demo.app");
        fs::write(&package, b"app").unwrap();
        let project = ProjectInfo {
            arkui_x: None,
            name: "Demo".into(),
            root: root.clone(),
            bundle_name: Some("org.demo".into()),
            modules: vec![ModuleInfo {
                name: "entry".into(),
                kind: ModuleKind::Entry,
                root: root.join("entry"),
                targets: vec![ModuleTargetInfo {
                    name: "default".into(),
                    apply_to_products: vec![],
                }],
                abilities: vec!["EntryAbility".into()],
                device_types: vec!["phone".into()],
            }],
            products: vec![ProductInfo {
                name: "default".into(),
                bundle_name: Some("org.demo".into()),
                compatible_sdk_version: Some(compatible_sdk.into()),
                ..Default::default()
            }],
            build_modes: vec!["debug".into(), "release".into()],
        };
        let request = CloudTestRequest {
            project_root: root.clone(),
            module_root: root.join("entry"),
            module_name: "entry".into(),
            product: "default".into(),
            target_name: "default".into(),
            build_mode: "debug".into(),
            bundle_name: "org.demo".into(),
            categories: vec![AppAnalyzerCategory::Ux, AppAnalyzerCategory::Performance],
            toolchain: ToolchainSettings::default(),
        };
        (temp, project, request)
    }

    fn make_runner(host: Arc<Host>) -> HypiumRunner {
        HypiumRunner::new(host, Arc::new(Device), Arc::new(Dap))
    }

    #[test]
    fn preflight_is_read_only_and_reports_provider_states() {
        let (temp, project, request) = fixture("6.1.0(23)");
        let package = temp.path().canonicalize().unwrap().join("demo.app");
        let cancel = AtomicBool::new(false);

        let host = Arc::new(Host::new(false, None, package.clone()));
        let runner = make_runner(host.clone());
        let review = preflight(&runner, &project, &request, &cancel).unwrap();
        assert_eq!(
            review.state,
            CloudTestState::Unavailable(CloudTestUnavailableReason::NotConfigured)
        );
        assert_eq!(host.build_calls.load(Ordering::SeqCst), 0);

        let host = Arc::new(Host::new(
            true,
            Some(CloudTestState::SignedOut),
            package.clone(),
        ));
        let runner = make_runner(host.clone());
        let review = preflight(&runner, &project, &request, &cancel).unwrap();
        assert_eq!(review.state, CloudTestState::SignedOut);
        assert!(review.confirmation().is_none());

        let denied = CloudTestState::PermissionDenied(CloudTestPermissionIssue::AppNotRegistered {
            bundle: "org.demo".into(),
        });
        let host = Arc::new(Host::new(true, Some(denied.clone()), package.clone()));
        let runner = make_runner(host.clone());
        let review = preflight(&runner, &project, &request, &cancel).unwrap();
        assert_eq!(review.state, denied);

        let host = Arc::new(Host::new(true, Some(ready()), package));
        let runner = make_runner(host.clone());
        let review = preflight(&runner, &project, &request, &cancel).unwrap();
        assert!(matches!(review.state, CloudTestState::Ready { .. }));
        assert!(review.confirmation().is_some());
        assert_eq!(host.build_calls.load(Ordering::SeqCst), 0);
        assert_eq!(host.submit_calls.load(Ordering::SeqCst), 0);

        let (_, new_project, new_request) = fixture("6.1.0(24)");
        let host = Arc::new(Host::new(
            true,
            Some(ready()),
            package_path(&new_project, &new_request),
        ));
        let runner = make_runner(host);
        let review = preflight(&runner, &new_project, &new_request, &cancel).unwrap();
        assert_eq!(
            review.state,
            CloudTestState::Unavailable(CloudTestUnavailableReason::CompatibleSdkTooNew {
                version: "6.1.0(24)".into(),
                maximum: 23,
            })
        );
    }

    fn package_path(project: &ProjectInfo, request: &CloudTestRequest) -> PathBuf {
        let root = if project.root.as_os_str().is_empty() {
            request.project_root.clone()
        } else {
            project.root.clone()
        };
        root.join("demo.app")
    }

    #[test]
    fn sign_in_updates_the_following_preflight() {
        let (temp, project, request) = fixture("6.1.0(23)");
        let package = temp.path().canonicalize().unwrap().join("demo.app");
        let host = Arc::new(Host::new(true, Some(CloudTestState::SignedOut), package));
        *host.signed_in.lock().unwrap() = Some(ready());
        let runner = make_runner(host.clone());
        let cancel = AtomicBool::new(false);
        assert_eq!(
            preflight(&runner, &project, &request, &cancel)
                .unwrap()
                .state,
            CloudTestState::SignedOut
        );
        assert_eq!(sign_in(&runner, &cancel).unwrap(), "Dev");
        assert_eq!(host.sign_in_calls.load(Ordering::SeqCst), 1);
        assert!(matches!(
            preflight(&runner, &project, &request, &cancel)
                .unwrap()
                .state,
            CloudTestState::Ready { .. }
        ));
    }

    #[test]
    fn start_requires_matching_confirmation_before_building_or_uploading() {
        let (temp, project, request) = fixture("6.1.0(23)");
        let package = temp.path().canonicalize().unwrap().join("demo.app");
        let host = Arc::new(Host::new(true, Some(ready()), package));
        let runner = make_runner(host.clone());
        let cancel = AtomicBool::new(false);
        let review = preflight(&runner, &project, &request, &cancel).unwrap();
        let confirmation = review.confirmation().unwrap();
        assert_eq!(host.build_calls.load(Ordering::SeqCst), 0);
        assert_eq!(host.submit_calls.load(Ordering::SeqCst), 0);

        let mut changed = request.clone();
        changed.build_mode = "release".into();
        assert!(start(&runner, &project, &changed, &confirmation, &cancel).is_err());
        assert_eq!(host.build_calls.load(Ordering::SeqCst), 0);
        assert_eq!(host.submit_calls.load(Ordering::SeqCst), 0);

        let cancelled = AtomicBool::new(true);
        assert!(start(&runner, &project, &request, &confirmation, &cancelled).is_err());
        assert_eq!(host.build_calls.load(Ordering::SeqCst), 0);
        assert_eq!(host.submit_calls.load(Ordering::SeqCst), 0);

        let task = start(&runner, &project, &request, &confirmation, &cancel).unwrap();
        assert_eq!(task.id, "task-1");
        assert_eq!(task.status, CloudTestTaskStatus::Queued);
        assert_eq!(task.devices, vec![device()]);
        assert_eq!(host.build_calls.load(Ordering::SeqCst), 1);
        assert_eq!(host.submit_calls.load(Ordering::SeqCst), 1);

        let updated = status(&runner, &project, &task, &cancel).unwrap();
        assert_eq!(updated.status, CloudTestTaskStatus::Running);
        assert_eq!(updated.message, "running");
        assert_eq!(host.status_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn remote_device_state_is_read_only_and_uses_provider_auth_states() {
        let (temp, _project, _request) = fixture("6.1.0(23)");
        let package = temp.path().canonicalize().unwrap().join("demo.app");
        let cancel = AtomicBool::new(false);

        let host = Arc::new(Host::new(false, None, package.clone()));
        let runner = make_runner(host.clone());
        assert_eq!(
            remote_device_state(&runner, "org.demo", &cancel).unwrap(),
            CloudTestState::Unavailable(CloudTestUnavailableReason::NotConfigured)
        );
        assert_eq!(host.build_calls.load(Ordering::SeqCst), 0);
        assert_eq!(host.submit_calls.load(Ordering::SeqCst), 0);

        let host = Arc::new(Host::new(
            true,
            Some(CloudTestState::SignedOut),
            package.clone(),
        ));
        *host.signed_in.lock().unwrap() = Some(ready());
        let runner = make_runner(host.clone());
        assert_eq!(
            remote_device_state(&runner, "org.demo", &cancel).unwrap(),
            CloudTestState::SignedOut
        );
        assert_eq!(sign_in(&runner, &cancel).unwrap(), "Dev");
        assert_eq!(host.sign_in_calls.load(Ordering::SeqCst), 1);
        assert!(matches!(
            remote_device_state(&runner, "org.demo", &cancel).unwrap(),
            CloudTestState::Ready { devices, .. } if devices == vec![device()]
        ));
        assert_eq!(host.build_calls.load(Ordering::SeqCst), 0);
        assert_eq!(host.submit_calls.load(Ordering::SeqCst), 0);

        let cancelled = AtomicBool::new(true);
        assert!(remote_device_state(&runner, "org.demo", &cancelled).is_err());
    }

    #[test]
    fn start_does_not_build_when_the_reviewed_state_is_no_longer_ready() {
        let (temp, project, request) = fixture("6.1.0(23)");
        let package = temp.path().canonicalize().unwrap().join("demo.app");
        let host = Arc::new(Host::new(true, Some(ready()), package));
        let runner = make_runner(host.clone());
        let cancel = AtomicBool::new(false);
        let review = preflight(&runner, &project, &request, &cancel).unwrap();
        let confirmation = review.confirmation().unwrap();
        host.set_access(Some(CloudTestState::SignedOut));
        assert!(start(&runner, &project, &request, &confirmation, &cancel).is_err());
        assert_eq!(host.build_calls.load(Ordering::SeqCst), 0);
        assert_eq!(host.submit_calls.load(Ordering::SeqCst), 0);
    }
}
