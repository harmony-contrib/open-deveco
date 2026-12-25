mod adapter;
mod drafts;

use super::*;
use crate::{
    i18n::{LanguageOption, init_i18n},
    panels::cloud as panel,
    services::set_app_services,
    store,
};
use nsh_testing::Headless;
use open_deveco_core::{
    BuildArtifact, BuildService, BuildTarget, CertificateInfo, KeyRequest, SignatureVerification,
    SigningConfig, SigningProvider, SigningSettings, cloud::Resource,
};
use std::{path::Path, time::Duration};

#[derive(Default)]
struct Mock {
    adapter: Option<adapter::Adapter>,
    uploaded: AtomicBool,
    deployed: AtomicBool,
    mappings: std::sync::atomic::AtomicUsize,
    pause: Mutex<Option<Pause>>,
    traces: Mutex<Vec<String>>,
    trace_archives: Mutex<Vec<PathBuf>>,
    fail_trace: AtomicBool,
    fail_invoke: AtomicBool,
    invocations: Mutex<Vec<String>>,
    queries: Mutex<Vec<(String, u16, &'static str)>>,
}

#[derive(PartialEq)]
enum Step {
    Account,
    Report,
    Invocation,
    Symbolication,
    Mapping(usize),
}
struct Pause {
    after: Step,
    entered: mpsc::Sender<()>,
    resume: mpsc::Receiver<()>,
}
impl Mock {
    fn pause_after(&self, completed: Step) {
        // Do not serialize the replacement request behind the paused one.
        let gate = self.pause.lock().unwrap().take_if(|p| p.after == completed);
        if let Some(gate) = gate {
            gate.entered.send(()).unwrap();
            gate.resume.recv_timeout(Duration::from_secs(5)).unwrap();
        }
    }
}
impl BuildService for Mock {
    fn name(&self) -> &'static str {
        "offline"
    }
    fn build(&self, _: &Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
        unreachable!()
    }
    fn sync_project(&self, _: &Path) -> CoreResult<()> {
        unreachable!()
    }
    fn agc_adapter(&self) -> Option<&dyn AgcAdapter> {
        self.adapter.as_ref().map(|a| a as &dyn AgcAdapter)
    }
    fn cloud_runtime(&self) -> Option<&dyn CloudRuntime> {
        Some(self)
    }
    fn signing_provider(&self) -> Option<&dyn SigningProvider> {
        Some(self)
    }
}
impl SigningProvider for Mock {
    fn settings(&self, _: &Path) -> CoreResult<SigningSettings> {
        unreachable!()
    }
    fn save(&self, _: &Path, _: &SigningSettings) -> CoreResult<SigningSettings> {
        unreachable!()
    }
    fn generate_key_and_csr(&self, _: &KeyRequest) -> CoreResult<()> {
        unreachable!()
    }
    fn generate_debug(&self, _: &str, _: &str) -> CoreResult<SigningConfig> {
        unreachable!()
    }
    fn certificate(&self, _: &Path) -> CoreResult<CertificateInfo> {
        unreachable!()
    }
    fn verify(&self, path: &Path) -> CoreResult<SignatureVerification> {
        Ok(SignatureVerification {
            block_version: 3,
            algorithm: "mock-signature".into(),
            certificate: CertificateInfo {
                subject: "Demo".into(),
                issuer: "Demo".into(),
                valid_from: "2026".into(),
                valid_until: "2036".into(),
                valid_now: true,
                sha256: "abc".into(),
            },
            package_sha256: [1; 32],
            debug: path.ends_with("debug.app"),
        })
    }
}
impl CloudRuntime for Mock {
    fn provider(&self) -> Option<&dyn Agc> {
        if self
            .adapter
            .as_ref()
            .is_some_and(|a| a.active_path().is_none())
        {
            return None;
        }
        Some(self)
    }
    fn invoke(
        &self,
        request: &Invocation,
        _: Arc<AtomicBool>,
        _: &mut dyn FnMut(Inspector) -> CoreResult<()>,
    ) -> CoreResult<String> {
        self.invocations
            .lock()
            .unwrap()
            .push(request.function.clone());
        self.pause_after(Step::Invocation);
        if self.fail_invoke.swap(false, Ordering::AcqRel) {
            return Err(CoreError::ProcessFailed("Invocation failed".into()));
        }
        Ok(format!("{} replied {}", request.function, request.body))
    }
}
impl CredentialStore for Mock {
    fn account(&self, _: &AtomicBool) -> CoreResult<Option<String>> {
        self.pause_after(Step::Account);
        if let Some(adapter) = &self.adapter {
            return Ok(adapter
                .active_path()
                .map(|path| path.file_name().unwrap().to_string_lossy().into_owned()));
        }
        Ok(Some("Offline".into()))
    }
    fn sign_in(&self, _: &AtomicBool) -> CoreResult<String> {
        unreachable!()
    }
    fn sign_out(&self, _: &AtomicBool) -> CoreResult<()> {
        Ok(())
    }
}
fn app() -> App {
    App {
        id: "sample".into(),
        name: "Demo".into(),
        bundle: "org.demo".into(),
    }
}
fn resource() -> Resource {
    Resource {
        kind: Kind::Function,
        name: "hello".into(),
        path: "workspace/CloudProgram/cloudfunctions/hello".into(),
    }
}
impl CloudProvider for Mock {
    fn projects(&self, _: &AtomicBool) -> CoreResult<Vec<App>> {
        Ok(vec![
            app(),
            App {
                id: "maps".into(),
                name: "Maps".into(),
                bundle: "org.maps".into(),
            },
        ])
    }
    fn deploy(&self, a: &App, root: &Path, r: &Resource, _: &AtomicBool) -> CoreResult<()> {
        assert_eq!(a, &app());
        assert_eq!(root, Path::new("workspace"));
        assert_eq!(r, &resource());
        self.deployed.store(true, Ordering::Release);
        Ok(())
    }
    fn sync_schema(&self, _: &App, _: &Path, _: &AtomicBool) -> CoreResult<()> {
        unreachable!()
    }
}
impl open_deveco_core::ProfilerService for Mock {
    fn name(&self) -> &'static str {
        "test"
    }
    fn start_capture(&self, _: &str, _: open_deveco_core::ProfileSampleKind) -> CoreResult<()> {
        unreachable!()
    }
    fn stop_capture(&self, _: &str) -> CoreResult<()> {
        unreachable!()
    }
    fn symbolicate_cloud_fault(
        &self,
        fault: &Fault,
        _: &Path,
        archive: Option<&Path>,
        _: &open_deveco_core::ToolchainSettings,
        _: Arc<AtomicBool>,
    ) -> CoreResult<SymbolicatedFaultLog> {
        let archive = archive.expect("Raw mode must not start symbolication");
        self.trace_archives
            .lock()
            .unwrap()
            .push(archive.to_path_buf());
        self.traces.lock().unwrap().push(fault.fingerprint.clone());
        // Intentionally finish after cancellation, just like a slow reader.
        self.pause_after(Step::Symbolication);
        if self.fail_trace.swap(false, Ordering::AcqRel) {
            return Err(CoreError::ProcessFailed("Invalid mapping".into()));
        }
        Ok(SymbolicatedFaultLog {
            warnings: vec![
                format!("Resolved {}", fault.fingerprint),
                format!("From {}", archive.file_name().unwrap().to_string_lossy()),
            ],
            ..Default::default()
        })
    }
}
impl ApmProvider for Mock {
    fn faults(&self, target: &App, days: u16, _: &AtomicBool) -> CoreResult<Vec<Fault>> {
        self.queries
            .lock()
            .unwrap()
            .push((target.id.clone(), days, "faults"));
        self.pause_after(Step::Report);
        if target.id == "maps" {
            return match days {
                1 => Ok(vec![]),
                30 => Err(CoreError::ProcessFailed("Access denied".into())),
                _ => Ok(vec![Fault {
                    title: "Maps crash".into(),
                    ..Default::default()
                }]),
            };
        }
        Ok(vec![
            Fault {
                kind: "Crash".into(),
                title: "Unexpected error".into(),
                fingerprint: "CRASH-1".into(),
                stack: "at start".into(),
                ..Default::default()
            },
            Fault {
                kind: "ANR".into(),
                title: "Blocked UI".into(),
                fingerprint: "ANR-2".into(),
                ..Default::default()
            },
            Fault {
                kind: "Crash".into(),
                title: "Click error".into(),
                fingerprint: "CRASH-3".into(),
                stack: "at click".into(),
                ..Default::default()
            },
        ])
    }
    fn metrics(&self, target: &App, days: u16, _: &AtomicBool) -> CoreResult<Vec<Metric>> {
        self.queries
            .lock()
            .unwrap()
            .push((target.id.clone(), days, "metrics"));
        self.pause_after(Step::Report);
        Ok(vec![Metric {
            name: "Frame rate".into(),
            value: if target.id == "maps" { 30. } else { 60. },
            unit: "fps".into(),
            timestamp: "12:00".into(),
        }])
    }
    fn upload_mapping(&self, _: &App, _: &Path, _: &AtomicBool) -> CoreResult<()> {
        let completed = self.mappings.fetch_add(1, Ordering::AcqRel) + 1;
        self.pause_after(Step::Mapping(completed));
        Ok(())
    }
}
impl AppDistributionProvider for Mock {
    fn upload(
        &self,
        team: &str,
        file: &Path,
        _: &AtomicBool,
        progress: &mut dyn FnMut(u8),
    ) -> CoreResult<()> {
        assert_eq!(team, "example");
        assert!(file.ends_with("release.app"));
        progress(42);
        self.uploaded.store(true, Ordering::Release);
        progress(100);
        Ok(())
    }
    fn review_status(&self, _: &App, _: &AtomicBool) -> CoreResult<String> {
        Ok("In review".into())
    }
}
struct Restore(AppServices);
impl Drop for Restore {
    fn drop(&mut self) {
        set_app_services(self.0.clone())
    }
}
#[component]
fn Harness() -> impl IntoElement {
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    store::seed_plugin_editor();
    state().update(|s| {
        s.project.root = "workspace".into();
        s.project.bundle_name = Some("org.demo".into());
        s.project.products.clear();
        s.cloud.loaded = true;
        s.cloud.fault_range = 1;
        s.cloud.selected = Some(resource());
        let book = Resource {
            name: "Book".into(),
            kind: Kind::ObjectType,
            path: "workspace/CloudProgram/clouddb/objecttypes/Book.json".into(),
        };
        let world = Resource {
            name: "world".into(),
            kind: Kind::Function,
            path: "workspace/CloudProgram/cloudfunctions/world".into(),
        };
        s.files[0].full_path = book.path.clone();
        s.files[1].full_path = world.path.join("index.js");
        s.active_file_index = None;
        s.cloud.update_inventory(
            Inventory {
                resources: vec![resource()],
                archives: vec!["batch/release/alpha".into(), "batch/release/beta".into()],
                ..Default::default()
            },
            None,
        );
        s.cloud.files.resources.extend([world, book]);
        s.open_tool(BottomTab::Requestor);
    });
    let _timer = set_interval(Duration::from_millis(20), poll);
    let body = view()
        .size_full()
        .flex_col()
        .child(text(|| {
            state().with(|s| {
                let selected = s.cloud.selected.as_ref().map_or("", |r| r.name.as_str());
                let file = s
                    .active_file_index
                    .map(|i| s.files[i].full_path.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                SharedString::from(format!("Selected {selected} in {file}"))
            })
        }))
        .child(crate::controls::secondary_button(
            "Show operation reports",
            || store::select_bottom_stripe_tab(BottomTab::Operation),
        ))
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .flex_row()
                .child(view().w(px(314.)).flex_col().child(panel::sidebar()))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .child(when(|| BottomTab::Requestor.visible(), panel::requestor))
                        .child(when(|| BottomTab::Operation.visible(), panel::analyzer)),
                ),
        )
        .child(crate::controls::secondary_button(
            "Standalone release",
            || {
                allow_upload(true);
                begin_release();
                package_built(Some(&BuildArtifact {
                    target: BuildTarget::App,
                    output_path: "workspace/build/outputs/default/example.app".into(),
                    signed: true,
                }));
                assert!(!busy());
            },
        ))
        .child(crate::windows::signing::upload())
        .child(crate::controls::floating_context_menu_layer());
    if app_services().build.agc_adapter().is_some() {
        crate::app_menu::install();
        body.child(crate::windows::settings_window())
    } else {
        body
    }
}
fn start_mock() -> (Restore, Arc<Mock>, Headless) {
    start_with(Mock::default())
}
fn start_with(mock: Mock) -> (Restore, Arc<Mock>, Headless) {
    let original = app_services();
    let restore = Restore(original.clone());
    let build = Arc::new(mock);
    set_app_services(AppServices {
        build: build.clone(),
        profiler: build.clone(),
        ..original
    });
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    // Desktop Tab navigation includes rows as well as text inputs.
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
    cfg.viewport = nsh_engine::Size::new(px(1600.), px(840.));
    (restore, build, Headless::start(cfg).unwrap())
}
#[test]
fn local_requests_need_no_account_and_remote_deployment_needs_confirmation() -> Result<(), String> {
    let (_restore, backend, mut ui) = start_mock();
    ui.wait_for("id:cloud.run")?;
    ui.press("id:cloud.run")?;
    ui.wait_for("hello replied {}")?;
    ui.right_click("hello replied {}")?;
    ui.press("Copy Visible Output")?;
    assert_eq!(ui.screen().clipboard(), Some("hello replied {}"));
    ui.press("id:cloud.connect")?;
    ui.wait_for("Offline")?;
    ui.press("id:cloud.deploy")?;
    ui.wait_for("id:cloud.confirm")?;
    assert!(!backend.deployed.load(Ordering::Acquire));
    ui.press("id:cloud.confirm")?;
    ui.wait_for("Operation completed")?;
    assert!(backend.deployed.load(Ordering::Acquire));
    ui.press("Review Status")?;
    ui.wait_for("In review")
}
const BOOK: &str = "Selected Book in workspace/CloudProgram/clouddb/objecttypes/Book.json";
const WORLD: &str = "Selected world in workspace/CloudProgram/cloudfunctions/world/index.js";

#[test]
fn resource_navigation_preserves_the_deployment_target_and_running_review() -> Result<(), String> {
    let (_restore, backend, mut ui) = start_mock();
    ui.wait_for("id:cloud.connect")?;
    ui.press("id:cloud.connect")?;
    ui.wait_for("Offline")?;
    ui.press("id:cloud.deploy")?;
    ui.wait_for("Deploy · hello → Demo")?;
    ui.press("id:cloud.function.world")?;
    ui.wait_for(WORLD)?;
    ui.wait_for("Deploy · hello → Demo")?;
    ui.press("id:cloud.confirm")?;
    ui.wait_for("Operation completed")?;
    assert!(backend.deployed.load(Ordering::Acquire));

    let (waiting, release) = pause(&backend, Step::Account);
    ui.press("Review Status")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    ui.press("id:cloud.object.Book")?;
    ui.wait_for(BOOK)?;
    ui.press("id:cloud.function.world")?;
    ui.wait_for(WORLD)?;
    ui.wait_for("Cancel >> nth=0")?;
    release.send(()).unwrap();
    ui.wait_for("In review")?;
    ui.wait_for(WORLD)?;
    ui.press("id:cloud.object.Book")?;
    ui.wait_for(BOOK)?;

    let (waiting, release) = pause(&backend, Step::Account);
    ui.press("Review Status")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    ui.press("Cancel >> nth=0")?;
    release.send(()).unwrap();
    ui.wait_for_gone("Cancel >> nth=0", Duration::from_secs(2))?;
    ui.press("id:cloud.function.world")?;
    ui.wait_for(WORLD)
}

#[test]
fn switching_functions_never_shows_another_functions_late_reply() -> Result<(), String> {
    let (_restore, backend, mut ui) = start_mock();
    ui.wait_for("id:cloud.run")?;
    let (waiting, release) = pause(&backend, Step::Invocation);
    ui.press("id:cloud.run")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    ui.press("id:cloud.function.world")?;
    ui.wait_for(WORLD)?;
    release.send(()).unwrap();
    ui.wait_for_gone("Cancel >> nth=0", Duration::from_secs(2))?;
    assert_eq!(ui.screen().count("hello replied {}")?, 0);
    ui.press("id:cloud.run")?;
    ui.wait_for("world replied {}")
}

#[test]
fn blank_resource_names_block_create_and_confirmation_stays_visible_while_busy()
-> Result<(), String> {
    let (_restore, backend, mut ui) = start_mock();
    ui.wait_for("id:cloud.new")?;
    ui.press("id:cloud.new")?;
    ui.press("Cloud Function")?;
    ui.wait_for("id:cloud.name")?;
    assert!(!ui.screen().enabled("id:cloud.create")?);
    ui.type_text("id:cloud.name", "   ")?;
    assert!(!ui.screen().enabled("id:cloud.create")?);
    ui.type_text("id:cloud.name", "example")?;
    assert!(ui.screen().enabled("id:cloud.create")?);
    ui.press("Cancel")?;
    ui.press("id:cloud.connect")?;
    ui.wait_for("Offline")?;
    ui.press("id:cloud.deploy")?;
    ui.wait_for("id:cloud.cancel-confirm")?;
    let (waiting, release) = pause(&backend, Step::Account);
    ui.press("Review Status")?;
    waiting
        .recv_timeout(Duration::from_secs(2))
        .map_err(|e| e.to_string())?;
    assert!(!ui.screen().enabled("id:cloud.cancel-confirm")?);
    assert!(!ui.screen().enabled("id:cloud.confirm")?);
    release.send(()).unwrap();
    ui.wait_for("In review")?;
    ui.set_viewport(nsh_engine::Size::new(px(1150.), px(325.)))?;
    let before = ui.screen().layout("id:cloud.confirm")?.unwrap();
    assert!(!before.clipped);
    ui.scroll("id:cloud.sidebar-scroll", px(120.))?;
    assert_eq!(
        before.bounds,
        ui.screen().layout("id:cloud.confirm")?.unwrap().bounds
    );
    ui.press("id:cloud.cancel-confirm")?;
    ui.wait_for_gone("id:cloud.confirm", Duration::from_secs(1))?;
    assert!(!backend.deployed.load(Ordering::Acquire));
    Ok(())
}

#[test]
fn reports_filter_freezes_by_fingerprint_and_show_metrics() -> Result<(), String> {
    let (_restore, _backend, mut ui) = start_mock();
    ui.wait_for("id:cloud.run")?;
    ui.press("id:cloud.connect")?;
    ui.wait_for("Offline")?;
    ui.press("Show operation reports")?;
    ui.wait_for("id:cloud.refresh")?;
    ui.wait_for("Unexpected error")?;
    ui.press("id:cloud.refresh")?;
    ui.wait_for("Unexpected error")?;
    ui.press("id:cloud.report.0")?;
    ui.wait_for("id:cloud.stack")?;
    ui.right_click("id:cloud.stack")?;
    ui.press("Copy Visible Output")?;
    assert_eq!(ui.screen().clipboard(), Some("at start"));
    ui.press("id:cloud.freeze")?;
    ui.wait_for("Blocked UI")?;
    ui.wait_for_gone("Unexpected error", Duration::from_secs(1))?;
    ui.type_text("id:cloud.fingerprint", "abc")?;
    ui.wait_for_gone("Blocked UI", Duration::from_secs(1))?;
    ui.press("id:cloud.metrics")?;
    ui.wait_for("60 fps")
}
fn pause_trace(backend: &Mock) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
    pause(backend, Step::Symbolication)
}
fn pause(backend: &Mock, after: Step) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (entered, waiting) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    *backend.pause.lock().unwrap() = Some(Pause {
        after,
        entered,
        resume,
    });
    (waiting, release)
}

#[test]
fn selecting_a_fault_replaces_the_pending_detail_and_skips_stale_results() -> Result<(), String> {
    let (_restore, backend, mut ui) = start_mock();
    ui.wait_for("id:cloud.connect")?;
    ui.press("Show operation reports")?;
    let (waiting, release) = pause_trace(&backend);
    ui.press("id:cloud.connect >> nth=1")?;
    ui.wait_for("id:cloud.report.0")?;
    ui.wait_for("at start")?;
    ui.press("Symbolicated Stack")?;
    ui.wait_for("id:cloud.trace-cancel")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    ui.press("id:cloud.report.2")?;
    ui.wait_for("at click")?;
    assert_eq!(ui.screen().count("at start")?, 0);
    ui.press("id:cloud.report.0")?;
    ui.press("id:cloud.report.2")?;
    release.send(()).unwrap();
    ui.wait_for("Resolved CRASH-3")?;
    assert_eq!(ui.screen().count("Resolved CRASH-1")?, 0);
    assert_eq!(*backend.traces.lock().unwrap(), ["CRASH-1", "CRASH-3"]);

    let (waiting, release) = pause_trace(&backend);
    backend.fail_trace.store(true, Ordering::Release);
    ui.press("id:cloud.report.0")?;
    ui.wait_for("at start")?;
    ui.wait_for("id:cloud.trace-cancel")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    ui.type_text("id:cloud.fingerprint", "")?;
    ui.press_key("tab")?;
    ui.press_key("tab")?;
    ui.press_key("enter")?;
    ui.wait_for("at click")?;
    release.send(()).unwrap();
    ui.wait_for("Resolved CRASH-3")?;
    assert_eq!(ui.screen().count("process failed: Invalid mapping")?, 0);
    Ok(())
}

#[test]
fn selecting_after_failure_cancellation_and_filter_changes_keeps_details_current()
-> Result<(), String> {
    let (_restore, backend, mut ui) = start_mock();
    ui.wait_for("id:cloud.connect")?;
    ui.press("Show operation reports")?;
    backend.fail_trace.store(true, Ordering::Release);
    ui.press("id:cloud.connect >> nth=1")?;
    ui.wait_for("at start")?;
    ui.press("Symbolicated Stack")?;
    ui.wait_for("process failed: Invalid mapping")?;
    let (waiting, release) = pause_trace(&backend);
    ui.press("id:cloud.report.2")?;
    ui.wait_for("id:cloud.trace-cancel")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    ui.press("id:cloud.trace-cancel")?;
    ui.wait_for("Operation interrupted")?;
    release.send(()).unwrap();
    ui.press("id:cloud.report.0")?;
    ui.wait_for("Resolved CRASH-1")?;
    assert_eq!(ui.screen().count("Operation interrupted")?, 0);
    ui.type_text("id:cloud.fingerprint", "CRASH-3")?;
    ui.wait_for("Resolved CRASH-3")?;
    ui.press("id:cloud.freeze")?;
    ui.wait_for("No Data >> nth=1")?;
    assert_eq!(ui.screen().count("at click")?, 0);
    Ok(())
}

#[test]
fn switching_archives_and_returning_to_raw_retires_the_old_mapping() -> Result<(), String> {
    let (_restore, backend, mut ui) = start_mock();
    ui.wait_for("id:cloud.connect")?;
    ui.press("Show operation reports")?;
    ui.press("id:cloud.connect >> nth=1")?;
    ui.wait_for("at start")?;
    assert!(backend.traces.lock().unwrap().is_empty());
    let (waiting, release) = pause_trace(&backend);
    ui.press("Symbolicated Stack")?;
    ui.wait_for("id:cloud.trace-cancel")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    ui.press("id:cloud.mapping-menu >> nth=1")?;
    ui.press("batch/release/beta")?;
    ui.wait_for("batch/release/beta >> nth=1")?;
    release.send(()).unwrap();
    ui.wait_for("From beta")?;
    assert_eq!(ui.screen().count("From alpha")?, 0);

    let (waiting, release) = pause_trace(&backend);
    ui.press("id:cloud.mapping-menu >> nth=0")?;
    ui.press("batch/release/alpha")?;
    ui.wait_for("id:cloud.trace-cancel")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(ui.screen().count("From beta")?, 0);
    ui.press("Raw Stack")?;
    ui.wait_for_gone("id:cloud.trace-cancel", Duration::from_secs(1))?;
    ui.wait_for("at start")?;
    release.send(()).unwrap();
    ui.press("Symbolicated Stack")?;
    ui.wait_for("From alpha")?;
    ui.press("id:cloud.mapping-menu >> nth=1")?;
    ui.press("Raw Stack >> nth=1")?;
    ui.wait_for_gone("From alpha", Duration::from_secs(1))?;
    ui.wait_for("at start")?;
    ui.right_click("id:cloud.stack")?;
    ui.press("Copy Visible Output")?;
    assert_eq!(ui.screen().clipboard(), Some("at start"));
    assert_eq!(
        backend
            .trace_archives
            .lock()
            .unwrap()
            .iter()
            .map(|p| p.file_name().unwrap().to_str().unwrap())
            .collect::<Vec<_>>(),
        ["alpha", "beta", "alpha", "alpha"]
    );
    Ok(())
}

#[test]
fn refreshing_archives_does_not_reassign_an_explicit_or_removed_mapping() {
    let files = Inventory {
        archives: vec!["alpha".into(), "beta".into()],
        ..Default::default()
    };
    let mut s = State::default();
    s.update_inventory(files.clone(), None);
    assert!(!s.symbolicated);
    s.select_mapping(None);
    s.update_inventory(files, None);
    assert!(s.mapping.is_none());
    s.select_mapping(Some("beta".into()));
    let cancel = Arc::new(AtomicBool::new(false));
    s.trace = Trace::Loading(cancel.clone());
    s.update_inventory(
        Inventory {
            archives: vec!["alpha".into()],
            ..Default::default()
        },
        None,
    );
    assert!(cancel.load(Ordering::Acquire));
    assert!(s.mapping.is_none() && !s.symbolicated);
}

#[test]
fn changing_apps_loads_only_the_visible_report_and_resets_search() -> Result<(), String> {
    let (_restore, backend, mut ui) = start_mock();
    ui.wait_for("id:cloud.connect")?;
    ui.press("id:cloud.connect")?;
    ui.wait_for("Offline")?;
    assert!(backend.queries.lock().unwrap().is_empty());
    ui.press("Show operation reports")?;
    ui.wait_for("Unexpected error")?;
    ui.press("id:cloud.days")?;
    ui.press("Last Month")?;
    ui.wait_for_gone("Last Week", Duration::from_secs(1))?;
    ui.wait_for("Unexpected error")?;
    ui.type_text("id:cloud.fingerprint", "CRASH-1")?;
    ui.press("id:cloud.apps >> nth=1")?;
    ui.press("Maps · org.maps")?;
    ui.wait_for("Maps crash")?;
    assert_eq!(ui.screen().count("Unexpected error")?, 0);
    assert_eq!(ui.screen().count("No Data")?, 0);
    ui.press("id:cloud.metrics")?;
    ui.wait_for("30 fps")?;
    ui.press("id:cloud.days")?;
    ui.press("Last Month")?;
    ui.wait_for_gone("Last Week", Duration::from_secs(1))?;
    ui.wait_for("30 fps")?;
    ui.press("id:cloud.apps >> nth=0")?;
    ui.press("Demo · org.demo")?;
    ui.wait_for("60 fps")?;
    assert_eq!(ui.screen().count("30 fps")?, 0);
    assert_eq!(
        *backend.queries.lock().unwrap(),
        [
            ("sample".into(), 7, "faults"),
            ("sample".into(), 30, "faults"),
            ("maps".into(), 7, "faults"),
            ("maps".into(), 1, "metrics"),
            ("maps".into(), 30, "metrics"),
            ("sample".into(), 30, "metrics"),
        ]
    );
    Ok(())
}

#[test]
fn switching_apps_cancels_the_provider_and_discards_late_errors() {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let apps = Mock::default().projects(&AtomicBool::new(false)).unwrap();
    let next = apps[1].clone();
    let mut state = State {
        app: Some(app()),
        apps,
        faults: Report::Loading,
        operation: Some(Operation {
            kind: Job::Report,
            receiver: Arc::new(Mutex::new(rx)),
            cancel: cancel.clone(),
            report: None,
        }),
        ..Default::default()
    };
    state.choose_app(&app());
    assert!(!cancel.load(Ordering::Acquire));
    assert!(matches!(state.faults, Report::Loading));
    state.choose_app(&next);
    assert!(cancel.load(Ordering::Acquire));
    assert!(tx.send(Event::Failed("Late error".into())).is_err());
    assert_eq!(state.app.as_ref(), Some(&next));
    assert!(state.needs_report());
}

#[test]
fn both_selectors_replace_in_flight_reports_without_waiting_for_the_old_app() -> Result<(), String>
{
    let (_restore, backend, mut ui) = start_mock();
    ui.wait_for("id:cloud.connect")?;
    ui.press("id:cloud.connect")?;
    ui.wait_for("Offline")?;
    let (waiting, release) = pause(&backend, Step::Report);
    ui.press("Show operation reports")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    ui.press("id:cloud.apps >> nth=0")?;
    ui.press("Maps · org.maps")?;
    ui.wait_for("Maps crash")?;
    assert_eq!(ui.screen().count("Maps")?, 2);
    release.send(()).unwrap();

    let (waiting, release) = pause(&backend, Step::Report);
    ui.press("id:cloud.metrics")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    ui.press("id:cloud.apps >> nth=1")?;
    ui.press("Demo · org.demo")?;
    ui.wait_for("60 fps")?;
    assert_eq!(ui.screen().count("Demo")?, 2);
    release.send(()).unwrap();
    ui.press("id:cloud.crash")?;
    ui.wait_for("Unexpected error")?;
    ui.press("id:cloud.metrics")?;
    ui.wait_for("60 fps")?;
    assert_eq!(ui.screen().count("30 fps")?, 0);
    Ok(())
}

#[test]
fn both_app_selectors_are_unavailable_during_a_review() -> Result<(), String> {
    let (_restore, backend, mut ui) = start_mock();
    ui.wait_for("id:cloud.connect")?;
    ui.press("id:cloud.connect")?;
    ui.wait_for("Offline")?;
    ui.press("Show operation reports")?;
    ui.wait_for("Unexpected error")?;
    let (waiting, release) = pause(&backend, Step::Account);
    ui.press("Review Status")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    for selector in ["id:cloud.apps >> nth=0", "id:cloud.apps >> nth=1"] {
        assert!(!ui.screen().enabled(selector)?);
    }
    release.send(()).unwrap();
    ui.wait_for("In review")?;
    ui.press("id:cloud.apps >> nth=1")?;
    ui.press("Maps · org.maps")?;
    ui.wait_for("Maps crash")
}

#[test]
fn only_a_successful_empty_report_shows_no_data() -> Result<(), String> {
    let (_restore, backend, mut ui) = start_mock();
    ui.wait_for("id:cloud.connect")?;
    ui.press("Show operation reports")?;
    ui.wait_for("id:cloud.refresh")?;
    assert_eq!(ui.screen().count("No Data")?, 0);
    ui.press("id:cloud.connect >> nth=1")?;
    ui.wait_for("Unexpected error")?;
    let (waiting, release) = pause(&backend, Step::Account);
    ui.press("id:cloud.apps >> nth=1")?;
    ui.press("Maps · org.maps")?;
    ui.wait_for("id:cloud.report-loading >> nth=1")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(ui.screen().count("No Data")?, 0);
    assert_eq!(ui.screen().count("Unexpected error")?, 0);
    ui.press("Cancel >> nth=0")?;
    release.send(()).unwrap();
    ui.wait_for("Operation interrupted")?;
    assert_eq!(ui.screen().count("No Data")?, 0);
    assert_eq!(ui.screen().count("Maps crash")?, 0);
    ui.press("id:cloud.days")?;
    ui.press("Last Month")?;
    ui.wait_for_gone("Last Week", Duration::from_secs(1))?;
    ui.wait_for("process failed: Access denied")?;
    assert_eq!(ui.screen().count("No Data")?, 0);
    ui.press("id:cloud.days")?;
    ui.press("Last 24 Hours")?;
    ui.wait_for_gone("Last Week", Duration::from_secs(1))?;
    ui.wait_for("No Data >> nth=1")?;
    ui.press("id:cloud.metrics")?;
    ui.wait_for("30 fps")?;
    ui.press("id:cloud.crash")?;
    ui.wait_for("No Data >> nth=1")?;
    assert_eq!(
        backend
            .queries
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, days, report)| *days == 1 && *report == "faults")
            .count(),
        1
    );
    Ok(())
}

#[test]
fn a_range_change_never_cancels_other_cloud_work() {
    let cancel = Arc::new(AtomicBool::new(false));
    let mut state = State {
        app: Some(app()),
        operation: Some(Operation {
            kind: Job::Account,
            receiver: Arc::new(Mutex::new(mpsc::channel().1)),
            cancel: cancel.clone(),
            report: None,
        }),
        faults: Report::Ready(Vec::new()),
        ..Default::default()
    };
    state.set_range(2);
    assert_eq!(state.range(), 2);
    assert!(state.needs_report());
    assert!(state.operation.is_some());
    assert!(!cancel.load(Ordering::Acquire));
}

#[test]
fn changing_the_report_range_during_refresh_keeps_only_the_latest_result() -> Result<(), String> {
    let (_restore, backend, mut ui) = start_mock();
    ui.wait_for("id:cloud.connect")?;
    ui.press("id:cloud.connect")?;
    ui.wait_for("Offline")?;
    ui.press("id:cloud.apps")?;
    ui.press("Maps · org.maps")?;
    ui.press("Show operation reports")?;
    ui.wait_for("Maps crash")?;
    let (waiting, release) = pause(&backend, Step::Account);
    ui.press("id:cloud.refresh")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    ui.press("id:cloud.days")?;
    ui.press("Last Month")?;
    ui.wait_for_gone("Last Week", Duration::from_secs(1))?;
    ui.wait_for("Last Month")?;
    ui.press("id:cloud.days")?;
    ui.press("Last 24 Hours")?;
    ui.wait_for_gone("Last Month", Duration::from_secs(1))?;
    ui.wait_for("Last 24 Hours")?;
    release.send(()).unwrap();
    ui.wait_for("No Data >> nth=1")?;
    assert_eq!(ui.screen().count("Maps crash")?, 0);
    assert_eq!(ui.screen().count("process failed: Access denied")?, 0);
    ui.press("id:cloud.metrics")?;
    ui.wait_for("30 fps")?;
    let (waiting, release) = pause(&backend, Step::Account);
    ui.press("id:cloud.refresh")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    ui.press("id:cloud.days")?;
    ui.press("Last Month")?;
    ui.wait_for_gone("Last 24 Hours", Duration::from_secs(1))?;
    ui.wait_for("Last Month")?;
    release.send(()).unwrap();
    ui.wait_for("30 fps")?;
    assert!(
        backend
            .queries
            .lock()
            .unwrap()
            .contains(&("maps".into(), 30, "metrics"))
    );
    ui.press("id:cloud.crash")?;
    ui.wait_for("Last 24 Hours")?;
    ui.wait_for("No Data >> nth=1")
}

#[test]
fn upload_product_requires_a_verified_release_and_reports_completion() -> Result<(), String> {
    let (_restore, backend, mut ui) = start_mock();
    ui.wait_for("id:cloud.run")?;
    ui.press("Upload Product")?;
    ui.wait_for("id:signing.team")?;
    ui.type_text("id:signing.team", "example")?;
    ui.type_text("id:signing.package", "release.app")?;
    ui.press("id:cloud.verify")?;
    ui.wait_for("V3 · mock-signature")?;
    assert!(!backend.uploaded.load(Ordering::Acquire));
    ui.press("id:cloud.upload")?;
    ui.wait_for("Upload Product  100%")?;
    assert!(backend.uploaded.load(Ordering::Acquire));
    Ok(())
}
#[test]
fn standalone_release_reports_missing_archive_instead_of_using_an_older_mapping()
-> Result<(), String> {
    let (_restore, _backend, mut ui) = start_mock();
    ui.wait_for("id:cloud.connect")?;
    ui.press("id:cloud.connect")?;
    ui.wait_for("Offline")?;
    ui.press("Standalone release")?;
    ui.wait_for("No matching mapping archive. Create a release archive before uploading mappings.")
}

#[test]
fn release_matching_accepts_only_the_current_workspace_and_product() {
    let release = ReleaseTarget {
        root: r"C:\work\demo".into(),
        account: "Offline".into(),
        app: app(),
        product: "dev".into(),
    };
    let native = Path::new(r"\\?\C:\work\demo");
    assert!(release.matches(&native.join("build/releases/batch/dev")));
    assert!(!release.matches(&native.join("build/releases/batch/prod")));
    assert!(!release.matches(&native.join("other/build/releases/batch/dev")));
    assert!(!release.matches(&Path::new(r"\\?\C:\work\demo2").join("build/releases/batch/dev")));
}

#[test]
fn changing_apps_drops_report_data_and_revokes_every_pending_grant() {
    let release = ReleaseTarget {
        root: "workspace".into(),
        account: "Offline".into(),
        app: app(),
        product: "dev".into(),
    };
    assert!(release.matches(Path::new("workspace/build/releases/batch/dev")));
    assert!(!release.matches(Path::new("another/build/releases/batch/dev")));
    assert!(!release.matches(Path::new("workspace/build/releases/batch/test")));
    let mut s = State {
        app: Some(app()),
        pending: Some(Action::Sync),
        faults: Report::Ready(vec![Fault::default()]),
        release: Some(release),
        auto_upload: true,
        ..Default::default()
    };
    s.select_app(None);
    assert!(
        !s.auto_upload
            && s.pending.is_none()
            && s.release.is_none()
            && matches!(s.faults, Report::Unrequested)
    );
}

#[test]
fn revoking_upload_during_account_check_or_first_mapping_blocks_later_requests() {
    for (step, count) in [(Step::Account, 0), (Step::Mapping(1), 1)] {
        let backend = Arc::new(Mock::default());
        let (waiting, release) = pause(&backend, step);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut state = State {
            auto_upload: true,
            operation: Some(Operation {
                kind: Job::AutomaticMapping,
                receiver: Arc::new(Mutex::new(mpsc::channel().1)),
                cancel: cancel.clone(),
                report: None,
            }),
            ..Default::default()
        };
        let worker = backend.clone();
        let task = std::thread::spawn(move || {
            let target = ReleaseTarget {
                root: "workspace".into(),
                account: "Offline".into(),
                app: app(),
                product: "dev".into(),
            };
            let dir = target.root.join("build/releases/batch/dev");
            let files = Inventory {
                archives: vec![dir.join("entry"), dir.join("shared")],
                ..Default::default()
            };
            send_mappings(worker.as_ref(), &target, &dir, files, &cancel)
        });
        waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        state.allow_upload(false);
        state.allow_upload(true); // A new opt-in cannot revive the old task.
        release.send(()).unwrap();
        assert!(matches!(task.join().unwrap().unwrap(), Event::Interrupted));
        assert_eq!(backend.mappings.load(Ordering::Acquire), count);
    }
}

#[test]
fn revoking_upload_preserves_other_cloud_work() {
    let cancel = Arc::new(AtomicBool::new(false));
    let mut state = State {
        operation: Some(Operation {
            kind: Job::Account,
            receiver: Arc::new(Mutex::new(mpsc::channel().1)),
            cancel: cancel.clone(),
            report: None,
        }),
        ..Default::default()
    };
    state.allow_upload(false);
    assert!(!cancel.load(Ordering::Acquire));
}

fn fn_resource(name: &str) -> Resource {
    Resource {
        kind: Kind::Function,
        name: name.into(),
        path: format!("workspace/CloudProgram/cloudfunctions/{name}").into(),
    }
}

fn program_resource() -> Resource {
    Resource {
        kind: Kind::Program,
        name: "CloudProgram".into(),
        path: "workspace/CloudProgram".into(),
    }
}

fn object_resource(name: &str) -> Resource {
    Resource {
        kind: Kind::ObjectType,
        name: name.into(),
        path: format!("workspace/CloudProgram/clouddb/objecttypes/{name}.json").into(),
    }
}

struct RequestorProject {
    inventory: Mutex<Inventory>,
    pause: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
    trigger_invoke: AtomicBool,
}

impl CloudProject for RequestorProject {
    fn inventory(&self, _: &Path) -> CoreResult<Inventory> {
        if let Some((entered, resume)) = self.pause.lock().unwrap().take() {
            entered.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        Ok(self.inventory.lock().unwrap().clone())
    }
    fn create(&self, _: &Path, _: &Scaffold) -> CoreResult<Vec<PathBuf>> {
        unreachable!()
    }
}

impl open_deveco_core::ProjectService for RequestorProject {
    fn cloud_project(&self) -> Option<&dyn CloudProject> {
        Some(self)
    }
    fn name(&self) -> &'static str {
        "cloud-requestor-test"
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
    fn list_recent_projects(&self) -> CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
        Ok(Vec::new())
    }
    fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
        Ok(())
    }
    fn list_project_files(&self, _: &Path) -> CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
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
    fn index_resources(&self, _: &Path) -> CoreResult<Vec<open_deveco_core::ResourceEntry>> {
        Ok(Vec::new())
    }
    fn extract_outline(
        &self,
        _: &Path,
        _: &str,
    ) -> CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
        Ok(Vec::new())
    }
    fn load_toolchain_settings(&self) -> CoreResult<open_deveco_core::ToolchainSettings> {
        Ok(Default::default())
    }
    fn save_toolchain_settings(&self, _: &open_deveco_core::ToolchainSettings) -> CoreResult<()> {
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
    fn detect_toolchain_settings(&self) -> CoreResult<open_deveco_core::ToolchainSettings> {
        Ok(Default::default())
    }
    fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    fn take_workspace_changed(&self) -> bool {
        self.trigger_invoke.swap(false, Ordering::AcqRel)
    }
    fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
        Ok(None)
    }
}

#[component]
fn RequestorHarness() -> impl IntoElement {
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    store::seed_plugin_editor();
    let initial = app_services()
        .project
        .cloud_project()
        .unwrap()
        .inventory(Path::new("workspace"))
        .unwrap();
    state().update(|s| {
        s.project.root = "workspace".into();
        s.project.bundle_name = Some("org.demo".into());
        s.cloud = State {
            loaded: true,
            fault_range: 1,
            ..Default::default()
        };
        s.cloud.update_inventory(initial, None);
        s.open_tool(BottomTab::Requestor);
    });
    let _timer = set_interval(Duration::from_millis(20), || {
        poll();
        if app_services().project.take_workspace_changed() {
            super::invoke(false);
        }
    });
    view()
        .size_full()
        .flex_col()
        .child(text(|| {
            let selected = get(|s| {
                s.selected
                    .as_ref()
                    .map_or_else(String::new, |r| r.name.clone())
            });
            SharedString::from(format!("TreeSelected {selected}"))
        }))
        .child(text(|| {
            let last = notices::history()
                .into_iter()
                .next()
                .map(|n| format!("{:?}:{}", n.level, n.message))
                .unwrap_or_default();
            SharedString::from(format!("LastNotice {last}"))
        }))
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .flex_row()
                .child(view().w(px(314.)).flex_col().child(panel::sidebar()))
                .child(view().flex_1().min_w(px(0.)).child(panel::requestor())),
        )
        .child(crate::controls::floating_context_menu_layer())
}

fn start_with_inventory(
    resources: Vec<Resource>,
) -> (Restore, Arc<Mock>, Arc<RequestorProject>, Headless) {
    start_with_inventory_scheme(resources, nsh_core::platform::ColorScheme::Light)
}

fn start_with_inventory_scheme(
    resources: Vec<Resource>,
    scheme: nsh_core::platform::ColorScheme,
) -> (Restore, Arc<Mock>, Arc<RequestorProject>, Headless) {
    let original = app_services();
    let restore = Restore(original.clone());
    let build = Arc::new(Mock::default());
    let project = Arc::new(RequestorProject {
        inventory: Mutex::new(Inventory {
            resources,
            ..Default::default()
        }),
        pause: Mutex::new(None),
        trigger_invoke: AtomicBool::new(false),
    });
    set_app_services(AppServices {
        build: build.clone(),
        profiler: build.clone(),
        project: project.clone(),
        ..original
    });
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RequestorHarness>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
    cfg.environment.color_scheme = scheme;
    cfg.viewport = nsh_engine::Size::new(px(1600.), px(840.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:cloud.requestor").unwrap();
    (restore, build, project, ui)
}

fn pause_inventory(project: &RequestorProject) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (entered, waiting) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    *project.pause.lock().unwrap() = Some((entered, resume));
    (waiting, release)
}

#[test]
fn refreshing_inventory_preserves_requestor_target_and_response_when_tree_is_on_another_function() {
    let hello = fn_resource("hello");
    let world = fn_resource("world");
    let files = Inventory {
        resources: vec![
            program_resource(),
            hello.clone(),
            world,
            object_resource("Book"),
        ],
        ..Default::default()
    };
    let mut s = State {
        selected: Some(hello.clone()),
        function: "world".into(),
        response: "world replied {}".into(),
        ..Default::default()
    };
    let notice = s.update_inventory(files, None);
    assert!(notice.is_none());
    assert!(s.requestor_notice.is_none());
    assert_eq!(s.selected, Some(hello));
    assert_eq!(s.function, "world");
    assert_eq!(s.response, "world replied {}");
}

#[test]
fn refreshing_after_deleting_active_function_resets_target_clears_response_and_notifies() {
    let alpha = fn_resource("alpha");
    let hello = fn_resource("hello");
    let world = fn_resource("world");
    let mut s = State {
        selected: Some(hello.clone()),
        function: "world".into(),
        response: "world replied {}".into(),
        requestor_error: Some("stale error".into()),
        ..Default::default()
    };
    let notice = s.update_inventory(
        Inventory {
            resources: vec![
                program_resource(),
                alpha,
                hello.clone(),
                object_resource("Book"),
            ],
            ..Default::default()
        },
        None,
    );
    let expected = Some(RequestorNotice::FunctionReset {
        missing: "world".into(),
        target: "hello".into(),
    });
    assert_eq!(notice, expected);
    assert_eq!(s.requestor_notice, expected);
    assert_eq!(s.selected, Some(hello));
    assert_eq!(s.function, "hello");
    assert!(s.response.is_empty());
    assert!(s.requestor_error.is_none());

    // Removing the last remaining function clears the Requestor target.
    s.response = "hello replied {}".into();
    let notice = s.update_inventory(
        Inventory {
            resources: vec![program_resource(), object_resource("Book")],
            ..Default::default()
        },
        None,
    );
    let expected_missing = Some(RequestorNotice::FunctionMissing {
        missing: "hello".into(),
    });
    assert_eq!(notice, expected_missing);
    assert_eq!(s.requestor_notice, expected_missing);
    assert!(s.selected.is_none());
    assert!(s.function.is_empty());
    assert!(s.response.is_empty());

    // Creating a new function switches Requestor to it without emitting a missing notice.
    let gamma = fn_resource("gamma");
    let created_path = gamma.path.join("index.js");
    s.function = "world".into();
    s.response = "world replied {}".into();
    let notice = s.update_inventory(
        Inventory {
            resources: vec![program_resource(), world, gamma.clone()],
            ..Default::default()
        },
        Some(&created_path),
    );
    assert!(notice.is_none());
    assert!(s.requestor_notice.is_none());
    assert_eq!(s.selected, Some(gamma));
    assert_eq!(s.function, "gamma");
    assert!(s.response.is_empty());
}

#[test]
fn refreshing_cloud_resources_preserves_dropdown_function_and_resets_when_deleted()
-> Result<(), String> {
    let hello = fn_resource("hello");
    let world = fn_resource("world");
    let book = object_resource("Book");
    let (_restore, backend, project, mut ui) = start_with_inventory(vec![
        program_resource(),
        hello.clone(),
        world.clone(),
        book.clone(),
    ]);

    ui.wait_for("id:cloud.function.hello")?;
    ui.press("id:cloud.function.hello")?;
    ui.wait_for("id:cloud.functions >> hello")?;
    ui.wait_for("TreeSelected hello")?;

    ui.press("id:cloud.functions")?;
    ui.press("id:cloud.requestor.function.world")?;
    ui.wait_for("id:cloud.functions >> world")?;
    ui.wait_for("TreeSelected hello")?;

    ui.press("id:cloud.run")?;
    ui.wait_for("world replied {}")?;
    assert_eq!(*backend.invocations.lock().unwrap(), ["world"]);

    let (waiting, release) = pause_inventory(&project);
    ui.press("id:cloud.refresh-files")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    release.send(()).unwrap();
    ui.wait_for_gone("Cancel >> nth=0", Duration::from_secs(2))?;
    ui.wait_for("id:cloud.functions >> world")?;
    ui.wait_for("world replied {}")?;
    assert_eq!(ui.screen().count("id:cloud.requestor-notice")?, 0);

    ui.press("id:cloud.run")?;
    ui.wait_for("world replied {}")?;
    assert_eq!(*backend.invocations.lock().unwrap(), ["world", "world"]);

    // Delete B (world) on disk, keep A (hello), and refresh resources.
    *project.inventory.lock().unwrap() = Inventory {
        resources: vec![program_resource(), hello, book],
        ..Default::default()
    };
    let (waiting, release) = pause_inventory(&project);
    ui.press("id:cloud.refresh-files")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    release.send(()).unwrap();
    ui.wait_for("id:cloud.requestor-notice")?;
    ui.wait_for("id:cloud.functions >> hello")?;
    ui.wait_for("Cloud function 'world' no longer exists. Requestor switched to 'hello'.")?;
    ui.wait_for(
        "LastNotice Warning:Cloud function 'world' no longer exists. Requestor switched to 'hello'.",
    )?;
    assert_eq!(ui.screen().count("world replied {}")?, 0);

    ui.press("id:cloud.dismiss-requestor-notice")?;
    ui.wait_for_gone("id:cloud.requestor-notice", Duration::from_secs(1))?;
    ui.press("id:cloud.run")?;
    ui.wait_for("hello replied {}")?;
    assert_eq!(
        *backend.invocations.lock().unwrap(),
        ["world", "world", "hello"]
    );
    Ok(())
}

#[test]
fn requestor_clears_target_and_disables_controls_when_last_function_is_deleted()
-> Result<(), String> {
    let hello = fn_resource("hello");
    let (_restore, _backend, project, mut ui) =
        start_with_inventory(vec![program_resource(), hello]);

    ui.wait_for("id:cloud.functions >> hello")?;
    ui.press("id:cloud.run")?;
    ui.wait_for("hello replied {}")?;

    *project.inventory.lock().unwrap() = Inventory {
        resources: vec![program_resource()],
        ..Default::default()
    };
    let (waiting, release) = pause_inventory(&project);
    ui.press("id:cloud.refresh-files")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    release.send(()).unwrap();
    ui.wait_for("id:cloud.requestor-notice")?;
    ui.wait_for("Cloud function 'hello' no longer exists. Requestor target was cleared.")?;
    assert_eq!(ui.screen().count("hello replied {}")?, 0);
    assert!(!ui.screen().enabled("id:cloud.functions")?);
    assert!(!ui.screen().enabled("id:cloud.run")?);
    assert!(!ui.screen().enabled("id:cloud.debug")?);

    ui.press("id:cloud.dismiss-requestor-notice")?;
    ui.wait_for("id:cloud.response-empty")?;
    ui.wait_for("No Cloud Functions found in this workspace.")
}

#[test]
fn requestor_error_banner_and_hover_feedback_work_in_light_and_dark_themes() -> Result<(), String> {
    for scheme in [
        nsh_core::platform::ColorScheme::Light,
        nsh_core::platform::ColorScheme::Dark,
    ] {
        let hello = fn_resource("hello");
        let world = fn_resource("world");
        let (_restore, backend, _project, mut ui) =
            start_with_inventory_scheme(vec![program_resource(), hello, world], scheme);

        ui.wait_for("id:cloud.functions >> hello")?;
        let idle = ui
            .screen()
            .view_style("id:cloud.functions")?
            .unwrap()
            .background_color;
        ui.hover("id:cloud.functions")?;
        let hovered = ui
            .screen()
            .view_style("id:cloud.functions")?
            .unwrap()
            .background_color;
        assert_ne!(idle, hovered);

        backend.fail_invoke.store(true, Ordering::Release);
        ui.press("id:cloud.run")?;
        ui.wait_for("id:cloud.requestor-error")?;
        ui.wait_for("process failed: Invocation failed")?;

        ui.press("id:cloud.functions")?;
        ui.press("id:cloud.requestor.function.world")?;
        ui.wait_for_gone("id:cloud.requestor-error", Duration::from_secs(1))?;
        assert_eq!(ui.screen().count("process failed: Invocation failed")?, 0);
    }
    Ok(())
}

#[test]
fn report_cache_distinguishes_unrequested_failed_empty_and_ready_per_app_and_range() {
    let mut s = State {
        app: Some(app()),
        fault_range: 1,
        ..Default::default()
    };
    assert!(s.needs_report());
    let key_7 = ReportKey {
        app_id: "sample".into(),
        days: 7,
    };
    let key_30 = ReportKey {
        app_id: "sample".into(),
        days: 30,
    };
    // Loading on 7d and cancelling via range switch to 30d does not leave 7d stuck in Loading.
    s.fault_cache.insert(key_7.clone(), Report::Loading);
    s.faults = Report::Loading;
    s.operation = Some(Operation {
        kind: Job::Report,
        receiver: Arc::new(Mutex::new(mpsc::channel().1)),
        cancel: Arc::new(AtomicBool::new(false)),
        report: Some(ReportTarget {
            app_id: "sample".into(),
            days: 7,
            metrics: false,
        }),
    });
    s.set_range(2);
    assert!(!s.fault_cache.contains_key(&key_7));
    assert!(s.needs_report());

    // Genuine empty response for 30d prevents looping while 7d remains unrequested.
    s.fault_cache
        .insert(key_30.clone(), Report::Ready(Vec::new()));
    s.faults = Report::Ready(Vec::new());
    assert!(!s.needs_report());

    // Switch to Metrics (1d), change Metrics range, and return to Faults (7d vs 30d).
    s.category = 4;
    assert!(s.needs_report());
    s.set_range(2);
    assert!(s.needs_report());
    s.category = 0;
    assert!(!s.needs_report());
    s.set_range(1);
    assert!(s.needs_report());

    // Failed state is cached per (app, range, kind) and does not loop on revisit.
    s.set_range(0);
    let key_1 = ReportKey {
        app_id: "sample".into(),
        days: 1,
    };
    s.fault_cache
        .insert(key_1, Report::Failed("Access denied".into()));
    s.faults = Report::Failed("Access denied".into());
    assert!(!s.needs_report());
    s.set_range(2);
    assert!(matches!(s.faults, Report::Ready(ref rows) if rows.is_empty()));
    s.set_range(0);
    assert!(matches!(s.faults, Report::Failed(ref msg) if msg == "Access denied"));
    assert!(!s.needs_report());
}

#[test]
fn switching_range_on_metrics_then_returning_to_faults_fetches_missing_and_keeps_empty()
-> Result<(), String> {
    let (_restore, backend, mut ui) = start_mock();
    ui.wait_for("id:cloud.connect")?;
    ui.press("id:cloud.connect")?;
    ui.wait_for("Offline")?;
    ui.press("Show operation reports")?;
    ui.wait_for("Unexpected error")?;

    ui.press("id:cloud.metrics")?;
    ui.wait_for("60 fps")?;

    // Switch to Maps on Metrics and change the Metrics range to Last Month (30d).
    ui.press("id:cloud.apps >> nth=1")?;
    ui.press("Maps · org.maps")?;
    ui.wait_for("30 fps")?;
    ui.press("id:cloud.days")?;
    ui.press("Last Month")?;
    ui.wait_for_gone("Last 24 Hours", Duration::from_secs(1))?;
    ui.wait_for("30 fps")?;

    // Switching back to Crash must fetch the missing (maps, 7d) faults automatically.
    ui.press("id:cloud.crash")?;
    ui.wait_for("Maps crash")?;
    assert_eq!(ui.screen().count("No Data")?, 0);

    // Genuine empty response on (maps, 1d) shows No Data and never loops when revisiting.
    ui.press("id:cloud.days")?;
    ui.press("Last 24 Hours")?;
    ui.wait_for_gone("Last Week", Duration::from_secs(1))?;
    ui.wait_for("No Data >> nth=1")?;
    ui.press("id:cloud.metrics")?;
    ui.wait_for("30 fps")?;
    ui.press("id:cloud.days")?;
    ui.press("Last 24 Hours")?;
    ui.wait_for_gone("Last Month", Duration::from_secs(1))?;
    ui.wait_for("30 fps")?;
    ui.press("id:cloud.crash")?;
    ui.wait_for("No Data >> nth=1")?;

    // Failed state on (maps, 30d) shows Retry and does not loop until Retry is pressed.
    ui.press("id:cloud.days")?;
    ui.press("Last Month")?;
    ui.wait_for_gone("Last 24 Hours", Duration::from_secs(1))?;
    ui.wait_for("id:cloud.report-error")?;
    ui.wait_for("process failed: Access denied")?;
    ui.press("id:cloud.metrics")?;
    ui.wait_for("30 fps")?;
    ui.press("id:cloud.crash")?;
    ui.wait_for("id:cloud.retry")?;
    let (waiting, release) = pause(&backend, Step::Report);
    ui.press("id:cloud.retry")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    ui.wait_for("id:cloud.report-loading")?;
    release.send(()).unwrap();
    ui.wait_for("id:cloud.report-error")?;

    assert_eq!(
        *backend.queries.lock().unwrap(),
        [
            ("sample".into(), 7, "faults"),
            ("sample".into(), 1, "metrics"),
            ("maps".into(), 1, "metrics"),
            ("maps".into(), 30, "metrics"),
            ("maps".into(), 7, "faults"),
            ("maps".into(), 1, "faults"),
            ("maps".into(), 30, "faults"),
            ("maps".into(), 30, "faults"),
        ]
    );
    Ok(())
}

#[test]
fn operation_analyzer_hover_and_error_states_work_in_light_and_dark_themes() -> Result<(), String> {
    for scheme in [
        nsh_core::platform::ColorScheme::Light,
        nsh_core::platform::ColorScheme::Dark,
    ] {
        let original = app_services();
        let restore = Restore(original.clone());
        let build = Arc::new(Mock::default());
        set_app_services(AppServices {
            build: build.clone(),
            profiler: build.clone(),
            ..original
        });
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.environment.color_scheme = scheme;
        cfg.viewport = nsh_engine::Size::new(px(1600.), px(840.));
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("id:cloud.connect")?;
        ui.press("id:cloud.connect")?;
        ui.wait_for("Offline")?;
        ui.press("id:cloud.apps")?;
        ui.press("Maps · org.maps")?;
        ui.press("Show operation reports")?;
        ui.wait_for("Maps crash")?;

        let idle = ui
            .screen()
            .view_style("id:cloud.days")?
            .unwrap()
            .background_color;
        ui.hover("id:cloud.days")?;
        let hovered = ui
            .screen()
            .view_style("id:cloud.days")?
            .unwrap()
            .background_color;
        assert_ne!(idle, hovered);

        ui.press("id:cloud.days")?;
        ui.press("Last Month")?;
        ui.wait_for("id:cloud.report-error")?;
        ui.wait_for("id:cloud.retry")?;
        drop(restore);
    }
    Ok(())
}

#[test]
fn requestor_function_selector_distinguishes_busy_state_for_pointer_and_keyboard()
-> Result<(), String> {
    const BUSY_DESCRIPTION: &str =
        "Cloud operation in progress. Function switching is disabled until it finishes.";

    for scheme in [
        nsh_core::platform::ColorScheme::Light,
        nsh_core::platform::ColorScheme::Dark,
    ] {
        let hello = fn_resource("hello");
        let world = fn_resource("world");
        let (_restore, backend, project, mut ui) =
            start_with_inventory_scheme(vec![program_resource(), hello, world], scheme);

        ui.wait_for("id:cloud.functions >> hello")?;
        assert!(ui.screen().enabled("id:cloud.functions")?);
        assert!(ui.screen().press_target("id:cloud.functions")?.is_some());
        let idle_a11y = ui
            .screen()
            .accessibility(Some("id:cloud.functions"))?
            .ok_or_else(|| "function selector accessibility node should exist".to_owned())?;
        assert!(!idle_a11y.disabled);
        assert_eq!(idle_a11y.expanded, Some(false));
        assert_eq!(
            idle_a11y.description.as_deref(),
            Some("Select Cloud Function")
        );

        let idle_style = ui
            .screen()
            .view_style("id:cloud.functions")?
            .ok_or_else(|| "function selector view style should exist".to_owned())?;
        ui.hover("id:cloud.functions")?;
        let hovered_style = ui
            .screen()
            .view_style("id:cloud.functions")?
            .ok_or_else(|| "hovered function selector style should exist".to_owned())?;
        assert_ne!(idle_style.background_color, hovered_style.background_color);

        // Open the function menu via pointer, then verify an already-open menu closes as soon
        // as an invocation begins so stale menu items cannot stay interactive.
        ui.press("id:cloud.functions")?;
        ui.wait_for("id:cloud.requestor.function.world")?;
        assert_eq!(
            ui.screen()
                .accessibility_state("id:cloud.functions")?
                .expanded,
            Some(true)
        );
        let (waiting, release) = pause(&backend, Step::Invocation);
        project.trigger_invoke.store(true, Ordering::Release);
        waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        ui.wait_for_gone("id:cloud.requestor.function.world", Duration::from_secs(1))?;

        // Pointer and accessibility states reflect the disabled busy state and explain why.
        assert!(!ui.screen().enabled("id:cloud.functions")?);
        assert!(ui.screen().press_target("id:cloud.functions")?.is_none());
        assert!(ui.press("id:cloud.functions").is_err());
        let busy_a11y = ui
            .screen()
            .accessibility(Some("id:cloud.functions"))?
            .ok_or_else(|| "busy function selector accessibility node should exist".to_owned())?;
        assert!(busy_a11y.disabled);
        assert_eq!(busy_a11y.expanded, Some(false));
        assert_eq!(busy_a11y.description.as_deref(), Some(BUSY_DESCRIPTION));

        let disabled_style = ui
            .screen()
            .view_style("id:cloud.functions")?
            .ok_or_else(|| "disabled function selector style should exist".to_owned())?;
        assert!(disabled_style.opacity < 1.0);
        assert_ne!(idle_style.background_color, disabled_style.background_color);
        ui.hover("id:cloud.functions")?;
        let disabled_hovered = ui
            .screen()
            .view_style("id:cloud.functions")?
            .ok_or_else(|| "hovered disabled selector style should exist".to_owned())?;
        assert_eq!(
            disabled_style.background_color,
            disabled_hovered.background_color
        );

        // Re-enabled after completion: both pointer and keyboard can open and switch functions.
        release.send(()).unwrap();
        ui.wait_for("hello replied {}")?;
        ui.wait_for_gone("Cancel >> nth=0", Duration::from_secs(2))?;
        assert!(ui.screen().enabled("id:cloud.functions")?);
        assert_eq!(
            ui.screen()
                .accessibility_description("id:cloud.functions")?
                .as_deref(),
            Some("Select Cloud Function")
        );

        ui.press("id:cloud.functions")?;
        ui.wait_for("id:cloud.requestor.function.world")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:cloud.requestor.function.world", Duration::from_secs(1))?;

        ui.type_text("id:cloud.body", "")?;
        let mut opened_by_keyboard = false;
        for _ in 0..5 {
            ui.press_key("shift+tab")?;
            ui.press_key("down")?;
            if ui.screen().count("id:cloud.requestor.function.world")? > 0 {
                opened_by_keyboard = true;
                break;
            }
        }
        assert!(
            opened_by_keyboard,
            "shift+tab should focus enabled selector"
        );
        ui.press_key("down")?;
        ui.press_key("return")?;
        ui.wait_for("id:cloud.functions >> world")?;

        // When focus already sits on the selector and an invocation starts, keyboard keys must
        // not expand the menu; cancelling must discard the response and re-enable switching.
        ui.type_text("id:cloud.body", "")?;
        let mut refocused = false;
        for _ in 0..5 {
            ui.press_key("shift+tab")?;
            ui.press_key("down")?;
            if ui.screen().count("id:cloud.requestor.function.hello")? > 0 {
                refocused = true;
                break;
            }
        }
        assert!(
            refocused,
            "shift+tab should focus selector before invocation"
        );
        ui.press_key("escape")?;
        ui.wait_for_gone("id:cloud.requestor.function.hello", Duration::from_secs(1))?;
        let (waiting, release) = pause(&backend, Step::Invocation);
        project.trigger_invoke.store(true, Ordering::Release);
        waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        for key in ["down", "space", "return", "up"] {
            ui.press_key(key)?;
            assert_eq!(ui.screen().count("id:cloud.requestor.function.hello")?, 0);
            assert_eq!(
                ui.screen()
                    .accessibility_state("id:cloud.functions")?
                    .expanded,
                Some(false)
            );
        }
        ui.type_text("id:cloud.body", "")?;
        for _ in 0..5 {
            ui.press_key("shift+tab")?;
            ui.press_key("down")?;
            assert_eq!(ui.screen().count("id:cloud.requestor.function.hello")?, 0);
        }

        ui.press("Cancel >> nth=0")?;
        release.send(()).unwrap();
        ui.wait_for_gone("Cancel >> nth=0", Duration::from_secs(2))?;
        ui.wait_for("Operation interrupted")?;
        assert_eq!(ui.screen().count("world replied {}")?, 0);
        assert!(ui.screen().enabled("id:cloud.functions")?);
        ui.press("id:cloud.functions")?;
        ui.press("id:cloud.requestor.function.hello")?;
        ui.wait_for("id:cloud.functions >> hello")?;

        // Re-enabled after an invocation failure as well.
        backend.fail_invoke.store(true, Ordering::Release);
        let (waiting, release) = pause(&backend, Step::Invocation);
        ui.press("id:cloud.run")?;
        waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!ui.screen().enabled("id:cloud.functions")?);
        release.send(()).unwrap();
        ui.wait_for("id:cloud.requestor-error")?;
        assert!(ui.screen().enabled("id:cloud.functions")?);
        assert_eq!(
            ui.screen()
                .accessibility_description("id:cloud.functions")?
                .as_deref(),
            Some("Select Cloud Function")
        );

        ui.type_text("id:cloud.body", "")?;
        let mut reopened_after_error = false;
        for _ in 0..5 {
            ui.press_key("shift+tab")?;
            ui.press_key("down")?;
            if ui.screen().count("id:cloud.requestor.function.world")? > 0 {
                reopened_after_error = true;
                break;
            }
        }
        assert!(
            reopened_after_error,
            "selector should re-enter Tab order after error"
        );
        ui.press_key("down")?;
        ui.press_key("return")?;
        ui.wait_for("id:cloud.functions >> world")?;
        ui.wait_for_gone("id:cloud.requestor-error", Duration::from_secs(1))?;
    }
    Ok(())
}
