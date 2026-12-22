//! Test, profiling and native build requests intentionally omit desktop
//! executable paths, SDK overrides, and all tablet environment variables.
use super::*;
use open_deveco_core::{
    LanguageBuildAction, LanguageBuildReport, LanguageBuildRequest, LanguageId,
    LanguageToolchainReport, LanguageToolchainService, ProfileReport, ProfileSampleKind,
    ProfileTarget, ProfilerService, ProjectInfo, TestEvent, TestId, TestKind, TestOptions,
    TestRunReport, TestRunRequest, TestService, TestSuite, ToolchainSettings,
};
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(feature = "server")]
mod server;
#[cfg(feature = "server")]
pub(super) use server::{Jobs, handle};

#[derive(Serialize, serde::Deserialize)]
struct TestRun {
    options: TestOptions,
    product: String,
    device_id: Option<String>,
    group: Option<(String, TestKind)>,
    targets: Vec<TestId>,
    coverage: bool,
}

#[derive(Serialize, serde::Deserialize)]
enum Request {
    Discover,
    Reserve,
    Events(u64, bool),
    Release(u64),
    Test(u64, TestRun),
    Detect(LanguageId, String),
    Preview(LanguageId, String),
    Bindings(LanguageId, String),
    Native(u64, LanguageId, String, LanguageBuildAction),
    Profile(String, ProfileSampleKind),
    Target(ProfileTarget),
    Stop(String),
    CancelCapture,
    Live,
    Parse(String),
}

impl Connection {
    fn workload<T: DeserializeOwned>(&self, request: Request) -> CoreResult<T> {
        self.call("workload", &request)
    }
    fn job<T: DeserializeOwned + Send>(
        &self,
        request: impl FnOnce(u64) -> Request,
        cancel: &AtomicBool,
        emit: &mut dyn FnMut(TestEvent),
    ) -> CoreResult<T> {
        if cancel.load(Ordering::Acquire) {
            return Err(failed("Cancelled before remote execution"));
        }
        let id = self.workload(Request::Reserve)?;
        let command = request(id);
        let result = std::thread::scope(|scope| {
            let worker = scope.spawn(move || self.workload::<T>(command));
            loop {
                if !worker.is_finished() {
                    std::thread::sleep(Duration::from_millis(150));
                }
                let done = worker.is_finished();
                let events: Vec<TestEvent> =
                    self.workload(Request::Events(id, cancel.load(Ordering::Acquire)))?;
                for event in events {
                    emit(event);
                }
                if done {
                    break;
                }
            }
            worker
                .join()
                .map_err(|_| failed("Remote execution worker failed"))?
        });
        let released = self.workload::<()>(Request::Release(id));
        result.and_then(|value| released.map(|_| value))
    }
}

impl TestService for Client {
    fn name(&self) -> &'static str {
        "companion-hypium"
    }
    fn discover(&self, project: &ProjectInfo) -> CoreResult<Vec<TestSuite>> {
        if self.connected_root().as_deref() != Some(project.root.as_path()) {
            return Ok(Vec::new());
        }
        self.project_connection(&project.root)?
            .workload(Request::Discover)
    }
    fn run(
        &self,
        request: &TestRunRequest,
        cancel: &AtomicBool,
        emit: &mut dyn FnMut(TestEvent),
    ) -> CoreResult<TestRunReport> {
        if request.debug.is_some() {
            return Err(invalid("Debug selected tests on the development node"));
        }
        let conn = self.project_connection(&request.project.root)?;
        let run = TestRun {
            options: request.options.clone(),
            product: request.product.clone(),
            device_id: request.device_id.clone(),
            group: request.group.clone(),
            targets: request.targets.clone(),
            coverage: request.coverage,
        };
        conn.job(|id| Request::Test(id, run), cancel, emit)
    }
}

type Live = (
    Vec<open_deveco_core::ProfilePoint>,
    Vec<open_deveco_core::energy::EnergySample>,
);
#[derive(Default)]
pub(super) struct Capture {
    token: Option<Arc<AtomicBool>>,
    live: Live,
    report: Option<ProfileReport>,
}

impl Client {
    fn profile(&self, request: Request) -> CoreResult<()> {
        let connection = self.connection()?;
        connection.workload::<()>(request)?;
        self.cancel_poll();
        let token = Arc::new(AtomicBool::new(true));
        let capture = Arc::downgrade(&self.capture);
        *self.capture.lock().unwrap_or_else(|e| e.into_inner()) = Capture {
            token: Some(token.clone()),
            ..Default::default()
        };
        std::thread::spawn(move || {
            while token.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(500));
                let Some(capture) = capture.upgrade() else {
                    break;
                };
                if !token.load(Ordering::Acquire) {
                    break;
                }
                if let Ok(live) = connection.workload::<Live>(Request::Live) {
                    let mut capture = capture.lock().unwrap_or_else(|e| e.into_inner());
                    if token.load(Ordering::Acquire) {
                        capture.live = live;
                    }
                }
            }
        });
        Ok(())
    }

    pub(super) fn cancel_poll(&self) {
        let mut capture = self.capture.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(token) = capture.token.take() {
            token.store(false, Ordering::Release);
        }
        *capture = Capture::default();
    }

    pub fn native_toolchain(&self, language: LanguageId) -> Arc<dyn LanguageToolchainService> {
        Arc::new(Native {
            client: self.clone(),
            language,
        })
    }
}

impl ProfilerService for Client {
    fn name(&self) -> &'static str {
        "companion-profiler"
    }
    fn start_capture(&self, device: &str, kind: ProfileSampleKind) -> CoreResult<()> {
        self.profile(Request::Profile(device.into(), kind))
    }
    fn start_target(&self, target: ProfileTarget) -> CoreResult<()> {
        self.profile(Request::Target(target))
    }
    fn stop_capture(&self, device: &str) -> CoreResult<()> {
        let report = self.connection()?.workload(Request::Stop(device.into()))?;
        self.cancel_poll();
        self.capture
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .report = report;
        Ok(())
    }
    fn cancel_capture(&self) {
        self.cancel_poll();
        if let Ok(connection) = self.connection() {
            std::thread::spawn(move || {
                let _ = connection.workload::<()>(Request::CancelCapture);
            });
        }
    }
    fn latest_report(&self) -> Option<ProfileReport> {
        self.capture
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .report
            .clone()
    }
    fn live_timeline(&self) -> Vec<open_deveco_core::ProfilePoint> {
        self.capture
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .live
            .0
            .clone()
    }
    fn live_energy(&self) -> Vec<open_deveco_core::energy::EnergySample> {
        self.capture
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .live
            .1
            .clone()
    }
    fn parse_cpuprofile(&self, source: &str) -> CoreResult<ProfileReport> {
        self.connection()?
            .workload(Request::Parse(source.to_owned()))
    }
}

struct Native {
    client: Client,
    language: LanguageId,
}

impl Native {
    fn paired(&self, root: Option<&Path>) -> CoreResult<(Arc<Connection>, String)> {
        let conn = self.client.connection()?;
        let path = conn.relative(root.unwrap_or(&conn.root))?;
        conn.synchronize()?;
        Ok((conn, path))
    }

    fn files(&self, c: &Connection, paths: &mut [PathBuf]) -> CoreResult<()> {
        for path in paths {
            let name = operations::wire(path)?;
            *path = if name
                .split('/')
                .any(|p| matches!(p, "build" | ".cxx" | "target"))
            {
                c.native_output(name)?
            } else {
                join(&c.root, name)?
            };
        }
        Ok(())
    }
}

impl LanguageToolchainService for Native {
    fn name(&self) -> &'static str {
        match self.language {
            LanguageId::Cpp => "cpp",
            LanguageId::Cangjie => "cj",
            LanguageId::Rust => "rs",
            _ => "unsupported",
        }
    }
    fn language(&self) -> LanguageId {
        self.language
    }
    fn detect_toolchain(
        &self,
        root: Option<&Path>,
        _: &ToolchainSettings,
    ) -> LanguageToolchainReport {
        self.paired(root)
            .and_then(|(c, path)| {
                let mut report: LanguageToolchainReport =
                    c.workload(Request::Detect(self.language, path))?;
                for file in &mut report.project_files {
                    *file = join(&c.root, operations::wire(file)?)?;
                }
                Ok(report)
            })
            .unwrap_or_else(|e| LanguageToolchainReport {
                language: self.language,
                backend_name: self.name().into(),
                available: false,
                sdk_or_root: None,
                compiler_path: None,
                package_manager_path: None,
                lsp_server_path: None,
                project_files: vec![],
                notes: e.to_string(),
            })
    }
    fn build_command_preview(&self, root: &Path, _: &ToolchainSettings) -> CoreResult<Vec<String>> {
        let (c, path) = self.paired(Some(root))?;
        c.workload(Request::Preview(self.language, path))
    }
    fn run(
        &self,
        action: LanguageBuildAction,
        job: &mut LanguageBuildRequest<'_>,
    ) -> CoreResult<LanguageBuildReport> {
        let (c, path) = self.paired(Some(job.root))?;
        let mut report: LanguageBuildReport = c.job(
            |id| Request::Native(id, self.language, path, action),
            job.cancel,
            &mut |event| {
                if let TestEvent::Output(s) = event {
                    (job.output)(s)
                }
            },
        )?;
        c.synchronize()?;
        self.files(&c, &mut report.artifacts)?;
        for d in &mut report.diagnostics {
            d.file = join(&c.root, operations::wire(&d.file)?)?;
        }
        Ok(report)
    }
    fn generate_bindings(
        &self,
        job: &mut LanguageBuildRequest<'_>,
    ) -> CoreResult<LanguageBuildReport> {
        self.run(LanguageBuildAction::GenerateBindings, job)
    }
    fn detect_bindings(&self, root: &Path) -> CoreResult<Vec<PathBuf>> {
        let (c, path) = self.paired(Some(root))?;
        let mut paths: Vec<PathBuf> = c.workload(Request::Bindings(self.language, path))?;
        self.files(&c, &mut paths)?;
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::{AllocationSite, ProfileArtifact, TraceSpan};

    #[test]
    fn paired_profile_reports_include_analysis_and_leave_recordings_on_the_host() {
        let mut report = ProfileReport {
            device_id: "phone".into(),
            spans: vec![TraceSpan {
                name: "Render".into(),
                ..Default::default()
            }],
            allocations: vec![AllocationSite {
                bytes: 512,
                ..Default::default()
            }],
            artifacts: vec![ProfileArtifact {
                extension: "htrace",
                data: std::sync::Arc::from(&b"raw trace"[..]),
            }],
            ..Default::default()
        };
        let mut wire = serde_json::to_value(&report).unwrap();
        assert!(wire.get("artifacts").is_none());
        report.artifacts.clear();
        assert_eq!(
            serde_json::from_value::<ProfileReport>(wire.clone()).unwrap(),
            report
        );

        // Older nodes send neither trace spans nor allocation data.
        let old = wire.as_object_mut().unwrap();
        old.remove("spans");
        old.remove("allocations");
        let old: ProfileReport = serde_json::from_value(wire).unwrap();
        assert_eq!(old.device_id, "phone");
        assert!(old.spans.is_empty() && old.allocations.is_empty() && old.artifacts.is_empty());
    }
}
