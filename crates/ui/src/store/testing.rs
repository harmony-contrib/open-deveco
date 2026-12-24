//! Workspace-local test tree. Only the current receiver can publish to the new project.
pub(crate) mod history;
pub(crate) mod recording;
use super::{Activity, BottomTab, StatusText, app_services, execution, state};
use nsh_base::editor::EditorDecoration;
use nsh_core::prelude::*;
use open_deveco_core::{
    CoreResult, FileCoverage, GutterTestKind, GutterTestMarker, TestEvent, TestId, TestKind,
    TestResult, TestRunReport, TestRunRequest, TestStatus, TestSuite,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    sync::mpsc,
};

#[derive(Clone, Default)]
pub(crate) struct Tree {
    pub history: history::History,
    pub auto_test: bool,
    pub by_duration: bool,
    pub expanded_assertion: Option<(String, TestId)>,
    pub options: open_deveco_core::TestOptions,
    pub evidence: Vec<open_deveco_core::TestEvidence>,
    auto_target: Option<AutoTarget>,
    rerun_pending: bool,
    pub suites: Vec<TestSuite>,
    pub results: BTreeMap<TestId, TestResult>,
    pub selected: Option<TestId>,
    pub error: String,
    pub scanning: bool,
    pub debug_session: Option<String>,
    pub cancelled: bool,
    pub coverage: Vec<FileCoverage>,
    pub show_coverage: bool,
    pub generation: u64,
}

#[derive(Clone, Default)]
struct Console(VecDeque<SharedString>);

pub(crate) fn tree() -> Signal<Tree> {
    crate::projects::local::<Tree>()
}
pub(crate) fn logs() -> Vec<SharedString> {
    crate::projects::local::<Console>().with(|c| c.0.iter().cloned().collect())
}

enum Update {
    Discovered(CoreResult<Vec<TestSuite>>),
    Event(TestEvent),
    Finished(CoreResult<TestRunReport>),
    Disconnected,
}

fn inbox() -> Signal<RefCell<Option<mpsc::Receiver<Update>>>> {
    crate::projects::local()
}

fn channel() -> mpsc::SyncSender<Update> {
    let (tx, rx) = mpsc::sync_channel(512);
    inbox().with_untracked(|slot| slot.replace(Some(rx)));
    tx
}

pub(super) fn reset() {
    recording::reset();
    if running() {
        super::cancel_active_build();
        state().update(|s| s.job = None);
    }
    inbox().with_untracked(|s| s.take());
    tree().set(Tree::default());
    crate::projects::local::<Console>().set(Console::default());
}

pub(super) fn open() {
    reset();
    refresh();
}

pub(crate) fn running() -> bool {
    super::activity() == Some(Activity::Tests)
}

pub(crate) fn refresh() {
    if running() {
        return;
    }
    let project = state().with_untracked(|s| s.project.clone());
    let service = app_services().tests;
    let tx = channel();
    tree().update(|s| {
        s.scanning = true;
        s.error.clear();
    });
    std::thread::spawn(move || {
        let _ = tx.send(Update::Discovered(service.discover(&project)));
    });
}

pub(super) fn is_report(relative: &std::path::Path) -> bool {
    if relative == std::path::Path::new("coverage") {
        return true;
    }
    let file = relative.strip_prefix("coverage").unwrap_or(relative);
    matches!(
        file.to_str(),
        Some("lcov.info" | "coverage.json" | "coverage-final.json" | "coverageReport.json")
    )
}

#[test]
fn only_generated_coverage_paths_preserve_results() {
    for (file, report) in [
        ("coverage", true),
        ("coverage/lcov.info", true),
        ("coverage-final.json", true),
        ("coverage/app.ts", false),
        ("src/main/coverage.json", false),
    ] {
        assert_eq!(is_report(std::path::Path::new(file)), report);
    }
}

pub(super) fn workspace_changed() {
    if running() {
        return;
    }
    tree().update(|t| {
        t.coverage.clear();
        t.show_coverage = false;
    });
    refresh();
}

pub(super) fn saved() {
    let path = state().with_untracked(|s| {
        s.files
            .get(s.active_file_index?)
            .filter(|f| !f.dirty)
            .map(|f| f.path.clone())
    });
    if let Some(path) = path {
        let code = path.ends_with(".ets") || path.ends_with(".ts");
        if code {
            tree().update(|t| t.rerun_pending = t.auto_test && t.auto_target.is_some());
        }
        tree().update(|s| {
            s.coverage.clear();
            s.show_coverage = false;
        });
        if code && (path.contains("/test/") || path.contains("/ohosTest/")) {
            refresh();
        }
    }
}

type AutoTarget = (Option<(String, TestKind)>, Vec<TestId>, Mode);
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Run,
    Coverage,
    Debug,
}

pub(crate) fn debugging() -> bool {
    tree().with(|t| t.debug_session.is_some())
}
pub(crate) fn can_run() -> bool {
    !recording::busy()
        && !super::build_busy()
        && !super::debug_active()
        && tree().with(|t| !t.scanning && !t.suites.is_empty())
}
pub(crate) fn can_cover() -> bool {
    can_run() && tree().with(|t| t.suites.iter().any(|s| s.kind == TestKind::LocalTest))
}
pub(crate) fn can_rerun() -> bool {
    can_run() && tree().with(|t| t.results.values().any(|r| r.status == TestStatus::Failed))
}

pub(crate) fn toggle_auto() {
    tree().update(|t| {
        t.auto_test = !t.auto_test;
        t.rerun_pending = false;
    });
}
pub(crate) fn run_all() {
    start(None, vec![], Mode::Run)
}
pub(crate) fn run_group(module: String, kind: TestKind) {
    start(Some((module, kind)), vec![], Mode::Run)
}
pub(crate) fn run_coverage() {
    if can_cover() {
        start(None, vec![], Mode::Coverage);
    }
}

pub(crate) fn cover(id: TestId) {
    start(None, vec![id], Mode::Coverage)
}

pub(crate) fn can_export() -> bool {
    !running()
        && tree().with(|s| {
            !s.results.is_empty() && s.results.values().all(|r| r.status != TestStatus::Running)
        })
}
pub(crate) fn export(format: open_deveco_core::TestReportFormat) {
    if !can_export() {
        return;
    }
    let service = app_services().tests;
    let project = state().with_untracked(|s| s.project.clone());
    let root = project.root.clone();
    let results = tree().with_untracked(|s| s.results.values().cloned().collect::<Vec<_>>());
    crate::plugins::background_task(
        move |_| {
            service
                .export_report(&project, &results, format)
                .map_err(|e| e.to_string())
        },
        move |result| {
            if super::current_project_root() != root {
                return;
            }
            match result {
                Ok(path) => {
                    super::set_status_custom(path.display().to_string());
                    drop(nsh_core::element::open_path(&path));
                }
                Err(e) => tree().update(|t| t.error = e),
            }
        },
    );
}
pub(crate) fn export_coverage(format: open_deveco_core::CoverageReportFormat) {
    if running() {
        return;
    }
    let service = app_services().tests;
    let project = state().with_untracked(|s| s.project.clone());
    let root = project.root.clone();
    let files = tree().with_untracked(|s| s.coverage.clone());
    if files.is_empty() {
        return;
    }
    crate::plugins::background_task(
        move |_| {
            service
                .export_coverage(&project, &files, format)
                .map_err(|e| e.to_string())
        },
        move |result| {
            if super::current_project_root() != root {
                return;
            }
            match result {
                Ok(path) => {
                    super::set_status_custom(path.display().to_string());
                    drop(nsh_core::element::open_path(&path));
                }
                Err(e) => tree().update(|s| s.error = e),
            }
        },
    );
}

pub(crate) fn can_generate() -> bool {
    !super::build_busy()
        && !super::debug_active()
        && state().with(|s| {
            s.active_file_index
                .and_then(|i| s.files.get(i))
                .is_some_and(|file| {
                    (file.path.ends_with(".ets") || file.path.ends_with(".ts"))
                        && s.project
                            .modules
                            .iter()
                            .any(|module| file.full_path.starts_with(module.root.join("src/main")))
                })
        })
}
pub(crate) fn generate_current(kind: TestKind, mock: bool) {
    if can_generate()
        && let Some(file) = super::active_file_index().and_then(super::plugin_file)
    {
        generate(file.full_path, super::editor_cursor_pos().0, kind, mock)
    }
}
pub(crate) fn generate(path: std::path::PathBuf, line: u32, kind: TestKind, mock: bool) {
    create(path, line, kind, mock, false)
}
pub(crate) fn is_test_source(path: &std::path::Path) -> bool {
    state().with_untracked(|s| {
        s.project
            .modules
            .iter()
            .any(|m| path.starts_with(m.root.join("src/main")))
    })
}

pub(crate) fn create_ui_current() {
    if can_generate()
        && let Some(file) = super::active_file_index().and_then(super::plugin_file)
    {
        create_ui(file.full_path, super::editor_cursor_pos().0)
    }
}
pub(crate) fn create_ui(path: std::path::PathBuf, line: u32) {
    create(path, line, TestKind::OhosInstrumentTest, false, true)
}
fn create(path: std::path::PathBuf, line: u32, kind: TestKind, mock: bool, ui: bool) {
    if super::build_busy() || super::debug_active() {
        return;
    }
    let module = state().with_untracked(|s| {
        s.project
            .modules
            .iter()
            .find(|m| path.starts_with(m.root.join("src/main")))
            .map(|m| m.root.clone())
    });
    let mut extra = vec![];
    if mock
        && kind == TestKind::LocalTest
        && let Some(dir) = &module
    {
        extra.extend([
            dir.join("src/mock/mock-config.json5"),
            dir.join("oh-package.json5"),
            super::current_project_root().join("oh-package.json5"),
        ]);
    }
    if super::has_dirty_path(|p| {
        p == path
            || p.ends_with("List.test.ets")
            || extra.iter().any(|e| p == e)
            || mock
                && module
                    .as_ref()
                    .is_some_and(|dir| p.starts_with(dir.join("src/mock")))
    }) {
        super::set_status_custom(nsh_core::t!("testing.save"));
        return;
    }
    let service = app_services().tests;
    let project = state().with_untracked(|s| s.project.clone());
    let root = project.root.clone();
    crate::plugins::background_task(
        move |_| {
            if ui {
                service.create_ui_test(&project, &path, line)
            } else {
                service.create_test(&project, &path, line, kind, mock)
            }
            .map_err(|e| e.to_string())
        },
        move |result| {
            if super::current_project_root() != root {
                return;
            }
            match result {
                Ok(file) => {
                    if mock
                        && let Some(module) = module
                        && let Some(name) = file
                            .file_name()
                            .and_then(|n| n.to_str())
                            .and_then(|n| n.strip_suffix("MockTest.test.ets"))
                    {
                        extra.push(module.join(format!("src/mock/{name}.mock.ets")));
                    }
                    extra.extend([file.with_file_name("List.test.ets"), file.clone()]);
                    super::files_written(&extra);
                    super::open_tab_by_path(&file);
                    refresh();
                }
                Err(e) => super::set_status_custom(e),
            }
        },
    );
}

pub(crate) fn rerun_failed() {
    let targets = tree().with_untracked(|t| {
        t.results
            .values()
            .filter(|r| r.status == TestStatus::Failed)
            .map(|r| r.id.clone())
            .collect::<Vec<_>>()
    });
    if !targets.is_empty() {
        start(None, targets, Mode::Run)
    }
}

pub(crate) fn run(id: TestId) {
    start(None, vec![id], Mode::Run)
}

pub(crate) fn debug(id: TestId) {
    start(None, vec![id], Mode::Debug)
}
pub(crate) fn run_configured(group: (String, TestKind), targets: Vec<TestId>, mode: Mode) {
    start(Some(group), targets, mode)
}

fn start(group: Option<(String, TestKind)>, targets: Vec<TestId>, mode: Mode) {
    crate::projects::on_project(move || start_in_project(group, targets, mode))
}

fn start_in_project(group: Option<(String, TestKind)>, targets: Vec<TestId>, mode: Mode) {
    if crate::companion::needs_node() {
        return;
    }
    if super::build_busy() || super::debug_active() || recording::busy() {
        return;
    }
    if !state().with_untracked(|s| s.tool_visible(BottomTab::Tests)) {
        state().update(|s| s.open_tool(BottomTab::Tests));
    }
    if tree().with_untracked(|t| t.scanning || t.suites.is_empty()) {
        return;
    }
    if state().with_untracked(|s| s.files.iter().any(|f| f.dirty)) {
        tree().update(|t| t.error = nsh_core::t!("testing.save"));
        return;
    }
    tree().update(|t| {
        // Auto-test never authorizes an installation on a connected device.
        let local = mode != Mode::Debug
            && match &group {
                Some((_, kind)) => *kind == TestKind::LocalTest,
                None if !targets.is_empty() => {
                    targets.iter().all(|id| id.kind == TestKind::LocalTest)
                }
                None => {
                    mode == Mode::Coverage || t.suites.iter().all(|s| s.kind == TestKind::LocalTest)
                }
            };
        t.auto_target = local.then(|| {
            // Never widen a local Run All into an instrument run if the next
            // discovery adds an ohosTest source set.
            let next = if group.is_none() && targets.is_empty() && mode == Mode::Run {
                t.suites
                    .iter()
                    .filter(|s| s.kind == TestKind::LocalTest)
                    .map(|s| s.id(None))
                    .collect()
            } else {
                targets.clone()
            };
            (group.clone(), next, mode)
        });
        t.rerun_pending = false;
        t.history.close();
        t.evidence.clear();
    });
    let mut req = state().with_untracked(|s| TestRunRequest {
        options: tree().with_untracked(|s| s.options.clone()),
        project: s.project.clone(),
        device_id: s.selected_device_id.clone(),
        toolchain: s.toolchain.clone(),
        product: super::configurations::active(s).product_name.clone(),
        group,
        targets,
        debug: (mode == Mode::Debug).then(|| open_deveco_core::DebugSessionConfig {
            initial_breakpoints: s.breakpoints.clone(),
            watches: s.watches.clone(),
            exceptions: s.exceptions,
            show_globals: super::configurations::active(s).show_globals,
            ..Default::default()
        }),
        coverage: mode == Mode::Coverage,
    });
    if req.product.is_empty() {
        req.product = "default".into();
    }
    let job = execution::Job::new(Activity::Tests);
    let token = job.token();
    state().update(|s| {
        s.job = Some(job);
        s.status_message = StatusText::Key("testing.running");
    });
    tree().update(|s| {
        s.error.clear();
        s.cancelled = false;
        s.expanded_assertion = None;
        s.coverage.clear();
        s.show_coverage = false;
        s.selected = req.targets.first().filter(|id| id.case.is_some()).cloned();
        s.results.retain(|id, _| {
            if let Some((module, kind)) = &req.group
                && req.targets.is_empty()
            {
                return *module != id.module || *kind != id.kind;
            }
            if req.coverage && req.targets.is_empty() {
                return id.kind != TestKind::LocalTest;
            }
            !req.targets.is_empty()
                && !req.targets.iter().any(|target| {
                    target.module == id.module
                        && target.kind == id.kind
                        && target.suite == id.suite
                        && (target.case.is_none() || target.case == id.case)
                })
        });
    });
    crate::projects::local::<Console>().set(Console::default());
    let tx = channel();
    let service = app_services().tests;
    std::thread::spawn(move || {
        let result = service.run(&req, token.flag(), &mut |event| {
            let _ = tx.send(Update::Event(event));
        });
        let _ = tx.send(Update::Finished(result));
    });
}

fn release_job(debug_session: Option<String>, status: &'static str) {
    state().update(|s| {
        // Discovery may run alongside a build or package operation.
        if s.activity() != Some(Activity::Tests) {
            return;
        }
        if let Some(id) = debug_session {
            if s.live_session_id() == Some(id.as_str()) {
                s.debug_snapshot = None;
                s.last_paused_location = None;
            }
            if s.tool_visible(BottomTab::Debug) {
                s.open_tool(BottomTab::Tests);
            }
        }
        s.job = None;
        s.status_message = StatusText::Key(status);
    });
}

pub(super) fn poll() {
    let events = inbox().with_untracked(|slot| {
        let mut slot = slot.borrow_mut();
        let mut events = vec![];
        if let Some(rx) = slot.as_ref() {
            for _ in 0..128 {
                match rx.try_recv() {
                    Ok(item) => {
                        // Retire a normal completion before its sender drops,
                        // even when it was the last event in this frame.
                        let done = matches!(item, Update::Discovered(_) | Update::Finished(_));
                        events.push(item);
                        if done {
                            *slot = None;
                            break;
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        *slot = None;
                        events.push(Update::Disconnected);
                        break;
                    }
                }
            }
        }
        events
    });
    let mut lines = vec![];
    for event in events {
        match event {
            Update::Disconnected => {
                let mut session = None;
                tree().update(|s| {
                    s.scanning = false;
                    s.cancelled = false;
                    s.error = nsh_core::t!("testing.disconnected");
                    s.results.retain(|_, r| r.status != TestStatus::Running);
                    session = s.debug_session.take();
                });
                release_job(session, "testing.failed");
            }
            Update::Discovered(result) => tree().update(|s| {
                s.scanning = false;
                s.generation += 1;
                match result {
                    Ok(suites) => {
                        let sources = suites
                            .iter()
                            .map(|suite| (suite.id(None), suite))
                            .collect::<BTreeMap<_, _>>();
                        let valid = |id: &TestId| {
                            sources
                                .get(&TestId {
                                    case: None,
                                    ..id.clone()
                                })
                                .is_some_and(|s| {
                                    id.case
                                        .as_ref()
                                        .is_none_or(|n| s.cases.iter().any(|c| c.matches_name(n)))
                                })
                        };
                        s.results.retain(|id, _| valid(id));
                        if s.selected.as_ref().is_some_and(|id| !valid(id)) {
                            s.selected = None;
                        }
                        s.suites = suites;
                    }
                    Err(e) => {
                        s.suites.clear();
                        s.selected = None;
                        s.error = e.to_string();
                    }
                }
            }),
            Update::Event(TestEvent::DebugStarted(handle)) => {
                tree().update(|t| t.debug_session = Some(handle.session_id.clone()));
                if let Some(snap) = app_services().dap.snapshot(&handle.session_id) {
                    state().update(|s| {
                        s.debug_console_logs.clear();
                        s.last_paused_location = None;
                        s.record_session(snap);
                        s.open_tool(BottomTab::Debug);
                    });
                }
            }
            Update::Event(TestEvent::Output(line)) => lines.push(line),
            Update::Event(TestEvent::Case(result)) => tree().update(|s| {
                if result.status == TestStatus::Failed && s.selected.is_none() {
                    s.selected = Some(result.id.clone());
                }
                s.results.insert(result.id.clone(), result);
            }),
            Update::Finished(result) => {
                let mut status = "testing.done";
                let mut debug_session = None;
                tree().update(|s| {
                    debug_session = s.debug_session.take();
                    s.results.retain(|_, r| r.status != TestStatus::Running);
                    match result {
                        Ok(report) => {
                            if report
                                .results
                                .iter()
                                .any(|r| r.status == TestStatus::Failed)
                            {
                                status = "testing.failed";
                            }
                            s.history.push(&report);
                            s.evidence = report.evidence;
                            for result in report.results {
                                if result.status != TestStatus::Running {
                                    s.results.insert(result.id.clone(), result);
                                }
                            }
                            s.error = report.errors.join("\n");
                            s.cancelled = report.cancelled;
                            s.coverage = report.coverage;
                            s.show_coverage = !s.coverage.is_empty();
                        }
                        Err(e) => s.error = e.to_string(),
                    }
                    if s.cancelled {
                        status = "testing.cancelled";
                    } else if !s.error.is_empty() {
                        status = "testing.failed";
                    }
                });
                release_job(debug_session, status);
            }
        }
    }
    recording::poll();
    if tree().with_untracked(|t| t.rerun_pending && !t.scanning)
        && can_run()
        && !state().with_untracked(|s| s.files.iter().any(|f| f.dirty))
    {
        let pending = tree().with_untracked(|t| t.auto_target.clone());
        tree().update(|t| t.rerun_pending = false);
        if let Some((group, targets, mode)) = pending {
            start(group, targets, mode);
        }
    }
    if !lines.is_empty() {
        crate::projects::local::<Console>().update(|c| {
            c.0.extend(lines.into_iter().map(SharedString::from));
            while c.0.len() > 600 {
                c.0.pop_front();
            }
        });
    }
}

pub(crate) fn decorations(split: impl Into<super::GroupId>) -> Memo<Vec<EditorDecoration>> {
    let split = split.into();
    let buffer = computed(move || {
        let idx = super::pane_file_index(split)?;
        let f = super::plugin_file(idx)?;
        (!f.dirty).then_some((f.path, f.content?))
    });
    computed(move || {
        let Some((path, content)) = buffer.get() else {
            return vec![];
        };
        tree().with(|t| {
            if !t.show_coverage {
                return vec![];
            }
            t.coverage
                .iter()
                .find(|file| file.path == path.as_str().replace('\\', "/"))
                .map(|file| super::tools::coverage::marks(file, content.lines().count()))
                .unwrap_or_default()
        })
    })
}

fn same_test_file(suite_file: &std::path::Path, full: &std::path::Path) -> bool {
    suite_file == full
        || full.ends_with(suite_file)
        || suite_file
            .file_name()
            .is_some_and(|name| full.file_name() == Some(name))
}

/// Map a live buffer marker onto the canonical Hypium/TestId namespace.
pub(crate) fn gutter_target(full_path: &std::path::Path, marker: &GutterTestMarker) -> TestId {
    let suites = tree().with_untracked(|t| t.suites.clone());
    let matched = suites
        .iter()
        .find(|suite| same_test_file(&suite.file, full_path));
    let module = state().with_untracked(|s| {
        s.project
            .modules
            .iter()
            .filter(|m| full_path.starts_with(&m.root))
            .max_by_key(|m| m.root.components().count())
            .map(|m| m.name.clone())
    });
    let module = module
        .or_else(|| matched.map(|s| s.module.clone()))
        .unwrap_or_else(|| "entry".into());
    let kind = matched.map(|s| s.kind).unwrap_or_else(|| {
        if full_path.components().any(|c| c.as_os_str() == "ohosTest") {
            TestKind::OhosInstrumentTest
        } else {
            TestKind::LocalTest
        }
    });
    match marker.kind {
        GutterTestKind::Suite => TestId {
            module,
            kind,
            suite: marker.suite.clone(),
            case: None,
        },
        GutterTestKind::Case => TestId {
            module,
            kind,
            suite: marker.suite.clone(),
            case: Some(marker.name.clone()),
        },
        GutterTestKind::Function => TestId {
            module,
            kind,
            suite: if marker.suite.is_empty() {
                marker.name.clone()
            } else {
                format!("{}::{}", marker.suite, marker.name)
            },
            case: None,
        },
    }
}

/// Last recorded result for an exact case or aggregated suite status.
pub(crate) fn gutter_status(id: &TestId) -> Option<TestStatus> {
    tree().with(|t| {
        if let Some(exact) = t.results.get(id) {
            return Some(exact.status);
        }
        if id.case.is_some() {
            return None;
        }
        let prefix = format!("{}.", id.suite);
        let rank = |status: TestStatus| match status {
            TestStatus::Failed => 3,
            TestStatus::Running => 2,
            TestStatus::Passed => 1,
            TestStatus::Skipped => 0,
        };
        let mut best: Option<TestStatus> = None;
        for row in t.results.values() {
            if row.id.module == id.module
                && row.id.kind == id.kind
                && (row.id.suite == id.suite || row.id.suite.starts_with(&prefix))
                && best.is_none_or(|current| rank(row.status) > rank(current))
            {
                best = Some(row.status);
            }
        }
        best
    })
}

pub(crate) fn gutter_status_for(
    full_path: &std::path::Path,
    marker: &GutterTestMarker,
) -> Option<TestStatus> {
    gutter_status(&gutter_target(full_path, marker))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        i18n::{LanguageOption, init_i18n},
        panels::testing as panel,
        services::set_app_services,
        store,
    };
    use nsh_testing::Headless;
    use open_deveco_core::{AppServices, ProjectInfo, TestCase, TestService};
    use std::{
        sync::{Arc, atomic::AtomicBool},
        time::Duration,
    };

    struct Runner;
    impl TestService for Runner {
        fn name(&self) -> &'static str {
            "fixture"
        }
        fn discover(&self, _: &ProjectInfo) -> CoreResult<Vec<TestSuite>> {
            Ok(vec![TestSuite {
                kind: TestKind::LocalTest,
                module: "entry".into(),
                name: "Math".into(),
                file: "Demo.test.ets".into(),
                line: 1,
                parents: vec![],
                skipped: false,
                cases: vec![
                    TestCase {
                        name: "adds".into(),
                        line: 2,
                        ..Default::default()
                    },
                    TestCase {
                        name: "fails".into(),
                        line: 4,
                        ..Default::default()
                    },
                ],
            }])
        }
        fn run(
            &self,
            req: &TestRunRequest,
            _: &AtomicBool,
            emit: &mut dyn FnMut(TestEvent),
        ) -> CoreResult<TestRunReport> {
            let suite = self.discover(&req.project)?.remove(0);
            let mut report = TestRunReport::default();
            if req.coverage {
                report.coverage.push(
                    serde_json::from_value(serde_json::json!({
                        "path":"active.ets", "lines":[{"line":1,"hits":1},{"line":2,"hits":0}],
                        "branches":[{"line":1,"covered":1,"total":3}]
                    }))
                    .unwrap(),
                );
            }
            for case in &suite.cases {
                let id = suite.id(Some(case));
                if !req.targets.is_empty() && !req.targets.contains(&id) {
                    continue;
                }
                let failed = case.name == "fails" && req.targets.is_empty();
                let row = TestResult {
                    id,
                    status: if failed {
                        TestStatus::Failed
                    } else {
                        TestStatus::Passed
                    },
                    duration_ms: Some(12),
                    message: if failed {
                        "expected 4, got 5".into()
                    } else {
                        format!("ran {}", case.name)
                    },
                    location: failed.then(|| (suite.file.clone(), 5, 8)),
                };
                emit(TestEvent::Case(row.clone()));
                report.results.push(row);
            }
            Ok(report)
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
        crate::projects::test_scope();
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        store::seed_plugin_editor();
        state().update(|s| {
            s.project.root = "workspace".into();
            s.files[1].path = "Demo.test.ets".into();
            for file in &mut s.files {
                file.full_path = s.project.root.join(file.path.as_str());
            }
            s.files[0].content = Some("first\nsecond".into());
            s.files[1].content = Some("suite\nadds\n\nfails\nexpect()".into());
        });
        open();
        let _timer = set_interval(Duration::from_millis(20), poll);
        let marks = decorations(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                state().with(|s| format!("Cursor {:?} {:?}", s.active_file_index, s.pending_jump))
            }))
            .child(text(move || format!("Marks {}", marks.get().len())))
            .child(text(|| format!("Lenses {}", panel::lenses(false).len())))
            .child(panel::panel())
            .child(crate::controls::floating_context_menu_layer())
    }

    #[test]
    fn hypium_discovers_filters_reruns_navigates_and_marks_coverage() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            tests: Arc::new(Runner),
            ..original
        });
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(1150.), px(580.));
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("adds")?;
        ui.press("id:hypium.run")?;
        ui.wait_for("expected 4, got 5")?;
        assert!(!ui.screen().selected("id:hypium.console")?);
        ui.press("id:hypium.filter")?;
        ui.wait_for_gone("adds", Duration::from_secs(1))?;
        ui.wait_for("fails")?;
        ui.right_click("expected 4, got 5")?;
        ui.press("Copy Message and Location")?;
        assert_eq!(
            ui.screen().clipboard(),
            Some("Demo.test.ets:5:8  expected 4, got 5")
        );
        ui.press("id:hypium.source")?;
        ui.wait_for("Cursor Some(1) Some((4, 7))")?;
        ui.wait_for("Lenses 3")?;
        ui.press("id:hypium.filter")?;
        ui.press("id:hypium.rerun")?;
        ui.wait_for("ran fails")?;
        ui.press("id:hypium.cover")?;
        ui.wait_for("50.0% (1/2)")?;
        ui.wait_for("33.3% (1/3)")?;
        ui.press("active.ets")?;
        ui.wait_for("Marks 2")?;
        ui.press("adds")?;
        ui.wait_for("ran adds")?;
        ui.wait_for("Marks 0")?;
        ui.press("id:hypium.console")?;
        assert!(ui.screen().selected("id:hypium.console")?);
        ui.press("id:hypium.coverage")?;
        ui.wait_for("Marks 2")?;
        ui.type_text("id:hypium.search", "fails")?;
        ui.wait_for_gone("adds", Duration::from_secs(1))
    }

    fn publish(lines: impl Iterator<Item = String>) {
        let tx = channel();
        for line in lines {
            tx.send(Update::Event(TestEvent::Output(line))).unwrap();
        }
        tx.send(Update::Finished(Ok(TestRunReport::default())))
            .unwrap();
        drop(tx);
        poll();
        poll();
        assert!(tree().with_untracked(|s| s.error.is_empty()));
    }

    #[component]
    fn LiveLog() -> impl IntoElement {
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        store::seed_plugin_editor();
        tree().update(|s| {
            s.suites = state().with_untracked(|s| Runner.discover(&s.project).unwrap())
        });
        // The 128th event is a normal completion, followed by sender teardown.
        publish((0..127).map(|i| format!("line-{i}")));
        // Append without a mouse press outside the selectable console.
        nsh_core::element::on_key_with("f8", Default::default(), |_| {
            publish(std::iter::once("last line".into()))
        });
        view()
            .size_full()
            .flex_col()
            .child(
                nsh_base::button()
                    .on_press(|| {
                        state().update(|s| s.job = Some(execution::Job::new(Activity::Packages)));
                        tree().update(|t| t.scanning = true);
                        drop(channel());
                        poll();
                        assert!(!tree().with_untracked(|t| t.scanning));
                        assert_eq!(store::activity(), Some(Activity::Packages));
                        state().update(|s| s.job = Some(execution::Job::new(Activity::Tests)));
                        tree().update(|s| s.debug_session = Some("orphan".into()));
                        drop(channel());
                        poll();
                        assert!(!store::build_busy());
                        assert!(tree().with_untracked(|t| t.debug_session.is_none()));
                    })
                    .child(text("Disconnect")),
            )
            .child(panel::panel())
            .child(crate::controls::floating_context_menu_layer())
    }

    #[test]
    fn output_keeps_selection_owner_and_releases_only_the_disconnected_test_job()
    -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LiveLog>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = nsh_engine::Size::new(px(490.), px(490.));
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("line-126")?;
        assert!(!ui.screen().layout("id:hypium.search")?.unwrap().clipped);
        let owner = ui.screen().id("id:hypium-log-text")?;
        ui.drag(
            "line-121",
            nsh_core::geometry::point(px(0.), px(40.)),
            Default::default(),
        )?;
        ui.press_key("f8")?;
        ui.wait_for("last line")?;
        assert_eq!(owner, ui.screen().id("id:hypium-log-text")?);
        ui.right_click("line-121")?;
        ui.press("text:Copy")?;
        assert!(
            ui.screen()
                .clipboard()
                .is_some_and(|text| text.contains("line-122"))
        );
        ui.right_click("last line")?;
        ui.press("Copy Line")?;
        assert_eq!(ui.screen().clipboard(), Some("last line"));
        ui.press("Disconnect")?;
        ui.wait_for(
            "The test worker stopped unexpectedly. Refresh the test tree or run the tests again.",
        )?;
        assert!(ui.screen().enabled("id:hypium.run")?);
        Ok(())
    }
}
