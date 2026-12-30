//! Workspace-local test tree. Only the current receiver can publish to the new project.
pub(crate) mod history;
pub(crate) mod recording;
use super::{Activity, BottomTab, StatusText, app_services, execution, state};
use nsh_base::editor::EditorDecoration;
use nsh_core::prelude::*;
use open_deveco_core::{
    CoreResult, FileCoverage, GutterTestKind, GutterTestMarker, RunConfiguration,
    RunConfigurationKind, TestCase, TestEvent, TestId, TestKind, TestResult, TestRunReport,
    TestRunRequest, TestStatus, TestSuite,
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
    pub run_results: BTreeMap<TestId, TestResult>,
    pub selected: Option<TestId>,
    pub error: String,
    pub scanning: bool,
    pub debug_session: Option<String>,
    pub cancelled: bool,
    pub coverage: Vec<FileCoverage>,
    pub show_coverage: bool,
    pub generation: u64,
}

impl Tree {
    pub(crate) fn current_run_status(&self) -> Option<&'static str> {
        if self.cancelled {
            Some("testing.cancelled")
        } else if !self.error.is_empty()
            || self
                .run_results
                .values()
                .any(|r| r.status == TestStatus::Failed)
        {
            Some("testing.failed")
        } else if !self.run_results.is_empty() {
            Some("testing.done")
        } else {
            None
        }
    }

    pub(crate) fn has_retained_results(&self) -> bool {
        self.results
            .keys()
            .any(|id| !self.run_results.contains_key(id))
    }

    pub(crate) fn is_retained_result(&self, id: &TestId) -> bool {
        self.results.contains_key(id) && !self.run_results.contains_key(id)
    }

    pub(crate) fn resolved_target<'a>(
        &'a self,
        id: &TestId,
    ) -> Option<(&'a TestSuite, Option<&'a TestCase>)> {
        resolved_target_in(&self.suites, id)
    }
}

fn resolved_target_in<'a>(
    suites: &'a [TestSuite],
    id: &TestId,
) -> Option<(&'a TestSuite, Option<&'a TestCase>)> {
    let resolved = TestSuite::resolve_id(suites, id)?;
    (id.case.is_none() || resolved.1.is_some()).then_some(resolved)
}

fn reconciled_id(suites: &[TestSuite], id: &TestId) -> Option<(TestId, Option<u32>, u32)> {
    let (suite, case) = resolved_target_in(suites, id)?;
    let new_line = case.map_or(suite.line, |c| c.line);
    let old_line = id.line;
    let mut next = id.clone();
    next.file.clone_from(&suite.file);
    next.line = Some(new_line);
    Some((next, old_line, new_line))
}

fn reconcile_results(suites: &[TestSuite], results: &mut BTreeMap<TestId, TestResult>) {
    for (old_id, mut row) in std::mem::take(results) {
        let Some((next_id, old_line, new_line)) = reconciled_id(suites, &old_id) else {
            continue;
        };
        if let Some(old_line) = old_line
            && old_line != new_line
            && let Some((path, loc_line, _)) = row.location.as_mut()
            && *path == next_id.file
            && *loc_line >= old_line
        {
            let shifted = i64::from(*loc_line) + (i64::from(new_line) - i64::from(old_line));
            *loc_line = shifted.max(1) as u32;
        }
        row.id = next_id.clone();
        results.insert(next_id, row);
    }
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

#[derive(Clone, Default)]
struct AutoRefreshDeferred(bool);

fn defer_auto_refresh() -> bool {
    if !super::power_save::enabled() {
        return false;
    }
    let slot = crate::projects::local::<AutoRefreshDeferred>();
    if !slot.with_untracked(|deferred| deferred.0) {
        slot.set(AutoRefreshDeferred(true));
    }
    true
}

/// Discover tests after Power Save Mode exits when automatic discovery was
/// deferred. Reads the latest project without replaying earlier requests.
pub(super) fn resume_after_power_save() {
    let slot = crate::projects::local::<AutoRefreshDeferred>();
    let pending = slot.with_untracked(|deferred| deferred.0);
    if pending {
        slot.set(AutoRefreshDeferred(false));
        refresh();
    }
}

pub(super) fn open() {
    reset();
    if !defer_auto_refresh() {
        refresh();
    }
}

pub(crate) fn running() -> bool {
    super::activity() == Some(Activity::Tests)
}

pub(crate) fn refresh() {
    let deferred = crate::projects::local::<AutoRefreshDeferred>();
    if deferred.with_untracked(|deferred| deferred.0) {
        deferred.set(AutoRefreshDeferred(false));
    }
    if running() || super::trust::safe_mode_active() {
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
    if !defer_auto_refresh() {
        refresh();
    }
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
        if code && (path.contains("/test/") || path.contains("/ohosTest/")) && !defer_auto_refresh()
        {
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
pub(crate) fn has_local_tests() -> bool {
    tree().with(|t| t.suites.iter().any(|s| s.kind == TestKind::LocalTest))
}

pub(crate) fn has_instrument_tests() -> bool {
    tree().with(|t| {
        t.suites
            .iter()
            .any(|s| s.kind == TestKind::OhosInstrumentTest)
    })
}

pub(crate) fn local_coverage_tooltip_key() -> &'static str {
    if tree().with(|t| t.suites.is_empty()) || has_local_tests() {
        if has_instrument_tests() {
            "testing.local_coverage_mixed_hint"
        } else {
            "testing.local_coverage"
        }
    } else {
        "testing.local_coverage_device_only_hint"
    }
}

pub(crate) fn can_cover() -> bool {
    can_run() && has_local_tests()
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

/// Run tests for an explicit run configuration without changing the active
/// configuration. Its kind selects the source set, its module limits the group,
/// and its filter narrows the run to one unique suite or case.
pub(crate) fn run_all_for(config: &RunConfiguration) -> Result<(), String> {
    let kind = match config.kind {
        RunConfigurationKind::LocalTest => TestKind::LocalTest,
        RunConfigurationKind::OhosTest => TestKind::OhosInstrumentTest,
        _ => return Err(nsh_core::t!("testing.unsupported_config").to_string()),
    };
    let module = config.module_name.clone();
    let filter = config.test_filter.clone();
    let mut outcome = Err(nsh_core::t!("status.task_lost").to_string());
    crate::projects::on_project(|| {
        outcome = start_in_project_with_filter(
            config,
            Some((module.clone(), kind)),
            Vec::new(),
            Some((kind, filter.as_str())),
            Mode::Run,
        );
    });
    outcome
}

/// Debug tests with an explicit run configuration's product, module and test
/// kind, without changing the active configuration.
pub(crate) fn debug_all_for(config: &RunConfiguration) -> Result<(), String> {
    let group = match config.kind {
        open_deveco_core::RunConfigurationKind::LocalTest => {
            Some((config.module_name.clone(), TestKind::LocalTest))
        }
        open_deveco_core::RunConfigurationKind::OhosTest => {
            Some((config.module_name.clone(), TestKind::OhosInstrumentTest))
        }
        _ => None,
    };
    let mut outcome = Err(nsh_core::t!("status.task_lost").to_string());
    crate::projects::on_project(|| {
        outcome = start_in_project_with(config, group, vec![], Mode::Debug);
    });
    outcome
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
    crate::projects::on_project(move || {
        let config = state().with_untracked(|s| super::configurations::active(s).clone());
        let _ = start_in_project_with(&config, group, targets, mode);
    })
}

fn format_ambiguity_warning(
    target: &TestId,
    conflicts: &[(&TestSuite, Option<&TestCase>)],
) -> String {
    let filter = target.filter_label();
    let files = TestSuite::conflict_locations(conflicts);
    nsh_core::t!(
        "testing.ambiguous_target",
        target = filter.as_str(),
        files = files.as_str()
    )
}

pub(crate) fn ambiguity_warning(suites: &[TestSuite], target: &TestId) -> Option<String> {
    let conflicts = TestSuite::filter_conflicts(suites, target);
    (!conflicts.is_empty()).then(|| format_ambiguity_warning(target, &conflicts))
}

fn ambiguous_target_message(suites: &[TestSuite], targets: &[TestId]) -> Option<String> {
    let resolved: Vec<_> = targets
        .iter()
        .filter_map(|target| TestSuite::resolve_id(suites, target))
        .collect();
    for target in targets {
        let conflicts = TestSuite::uncovered_filter_conflicts(suites, target, &resolved);
        if !conflicts.is_empty() {
            return Some(format_ambiguity_warning(target, &conflicts));
        }
    }
    None
}

fn start_in_project_with(
    config: &RunConfiguration,
    group: Option<(String, TestKind)>,
    targets: Vec<TestId>,
    mode: Mode,
) -> Result<(), String> {
    start_in_project_with_filter(config, group, targets, None, mode)
}

fn valid_filter_part(text: &str) -> bool {
    !text.is_empty()
        && text.trim() == text
        && !text.starts_with('-')
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || " ._-:/()[]+'@".contains(c))
}

fn parse_test_filter(filter: &str) -> Result<Option<(String, Option<String>)>, ()> {
    let trimmed = filter.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.split_once('#') {
        Some((suite, case)) => {
            if !valid_filter_part(suite) || !valid_filter_part(case) {
                return Err(());
            }
            Ok(Some((suite.to_owned(), Some(case.to_owned()))))
        }
        None => {
            if !valid_filter_part(trimmed) {
                return Err(());
            }
            Ok(Some((trimmed.to_owned(), None)))
        }
    }
}

fn resolve_configured_targets(
    suites: &[TestSuite],
    module: &str,
    kind: TestKind,
    filter: &str,
) -> Result<Vec<TestId>, String> {
    if module.trim().is_empty() {
        return Err(nsh_core::t!("test_configuration.missing_module").to_string());
    }
    let Some((suite, case)) = parse_test_filter(filter)
        .map_err(|_| nsh_core::t!("testing.filter_invalid", filter = filter.trim()).to_string())?
    else {
        return Ok(Vec::new());
    };
    let target = TestId {
        module: module.to_owned(),
        kind,
        suite,
        case,
        ..Default::default()
    };
    let conflicts = TestSuite::filter_conflicts(suites, &target);
    if !conflicts.is_empty() {
        return Err(format_ambiguity_warning(&target, &conflicts));
    }
    if TestSuite::resolve_id(suites, &target).is_none() {
        let label = target.filter_label();
        return Err(nsh_core::t!(
            "testing.filter_not_found",
            filter = label.as_str(),
            module = module
        )
        .to_string());
    }
    Ok(vec![target])
}

fn report_run_blocked(message: String) {
    tree().update(|t| {
        t.error = message.clone();
        t.show_coverage = false;
        t.history.close();
    });
    let label = nsh_core::t!("testing.failed");
    state().update(|s| s.status_message = StatusText::Key("testing.failed"));
    super::notices::job(
        false,
        false,
        SharedString::from(format!("{label} · {message}")),
    );
}

fn start_in_project_with_filter(
    config: &RunConfiguration,
    group: Option<(String, TestKind)>,
    mut targets: Vec<TestId>,
    configured_filter: Option<(TestKind, &str)>,
    mode: Mode,
) -> Result<(), String> {
    if super::trust::safe_mode_active() {
        super::trust::report_blocked();
        return Err(nsh_core::t!("trust.safe_mode_blocked").to_string());
    }
    if crate::companion::needs_node() {
        return Err(nsh_core::t!("run_anything.node_required").to_string());
    }
    if super::build_busy() || super::debug_active() || recording::busy() {
        return Err(nsh_core::t!("run_anything.busy").to_string());
    }
    if !state().with_untracked(|s| s.tool_visible(BottomTab::Tests)) {
        state().update(|s| s.open_tool(BottomTab::Tests));
    }
    if tree().with_untracked(|t| t.scanning) {
        return Err(nsh_core::t!("testing.scanning").to_string());
    }
    if tree().with_untracked(|t| t.suites.is_empty()) {
        return Err(nsh_core::t!("testing.empty").to_string());
    }
    if state().with_untracked(|s| s.files.iter().any(|f| f.dirty)) {
        tree().update(|t| t.error = nsh_core::t!("testing.save"));
        return Err(nsh_core::t!("testing.save").to_string());
    }
    if let Some((kind, filter)) = configured_filter {
        let resolved = tree().with_untracked(|t| {
            let module = group
                .as_ref()
                .map(|(module, _)| module.as_str())
                .unwrap_or_default();
            resolve_configured_targets(&t.suites, module, kind, filter)
        });
        match resolved {
            Ok(next) => targets = next,
            Err(message) => {
                report_run_blocked(message.clone());
                return Err(message);
            }
        }
    }
    if let Some(warning) = tree().with_untracked(|t| ambiguous_target_message(&t.suites, &targets))
    {
        report_run_blocked(warning.clone());
        return Err(warning);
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
        product: config.product_name.clone(),
        group,
        targets,
        debug: (mode == Mode::Debug).then(|| open_deveco_core::DebugSessionConfig {
            initial_breakpoints: s.breakpoints.clone(),
            watches: s.watches.clone(),
            exceptions: s.exceptions,
            show_globals: config.show_globals,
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
        s.run_results.clear();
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
                    if target.module != id.module || target.kind != id.kind {
                        return false;
                    }
                    if !target.file.as_os_str().is_empty()
                        && !id.file.as_os_str().is_empty()
                        && target.file != id.file
                    {
                        return false;
                    }
                    if target.case.is_some() {
                        target.suite == id.suite
                            && target.case == id.case
                            && (target.line.is_none()
                                || id.line.is_none()
                                || target.line == id.line)
                    } else {
                        target.suite == id.suite
                            || id.suite.starts_with(&format!("{}.", target.suite))
                    }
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
    Ok(())
}

fn finish_run_status(cancelled: bool, errored: bool, current_failed: bool) -> &'static str {
    if cancelled {
        "testing.cancelled"
    } else if errored || current_failed {
        "testing.failed"
    } else {
        "testing.done"
    }
}

fn release_job(debug_session: Option<String>, status: &'static str, detail: Option<String>) {
    let mut notice = None;
    state().update(|s| {
        // Discovery may run alongside a build or package operation.
        if s.activity() != Some(Activity::Tests) {
            return;
        }
        if let Some(id) = debug_session {
            if s.live_session_id() == Some(id.as_str()) {
                s.clear_debug_session();
            }
            if s.tool_visible(BottomTab::Debug) {
                s.open_tool(BottomTab::Tests);
            }
        }
        s.job = None;
        s.status_message = StatusText::Key(status);
        let base = s.status_message.resolve();
        let message = match detail.filter(|d| !d.trim().is_empty()) {
            Some(err) if status == "testing.failed" => {
                SharedString::from(format!("{base} · {err}"))
            }
            _ => base,
        };
        notice = Some((
            status == "testing.done",
            status == "testing.cancelled",
            message,
        ));
    });
    if let Some((success, cancelled, message)) = notice {
        super::notices::job(success, cancelled, message);
    }
}

fn record_compound_outcome(status: &'static str, detail: Option<String>) {
    let outcome = match status {
        "testing.cancelled" => super::compound::ChildOutcome::Cancelled,
        "testing.failed" => super::compound::ChildOutcome::Failed(
            detail.unwrap_or_else(|| nsh_core::t!("testing.failed").to_string()),
        ),
        _ => super::compound::ChildOutcome::Finished,
    };
    super::compound::record_outcome(outcome);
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
    let job_cancelled = super::activity() == Some(Activity::Tests) && super::cancelling();
    let mut lines = vec![];
    for event in events {
        match event {
            Update::Disconnected => {
                let mut session = None;
                let mut detail = None;
                let status = if job_cancelled {
                    tree().update(|s| {
                        s.scanning = false;
                        s.cancelled = true;
                        s.error.clear();
                        s.results.retain(|_, r| r.status != TestStatus::Running);
                        s.run_results.retain(|_, r| r.status != TestStatus::Running);
                        session = s.debug_session.take();
                    });
                    "testing.cancelled"
                } else {
                    let disconnected = nsh_core::t!("testing.disconnected");
                    tree().update(|s| {
                        s.scanning = false;
                        s.cancelled = false;
                        s.error = disconnected.clone();
                        s.results.retain(|_, r| r.status != TestStatus::Running);
                        s.run_results.retain(|_, r| r.status != TestStatus::Running);
                        session = s.debug_session.take();
                    });
                    detail = Some(disconnected);
                    "testing.failed"
                };
                release_job(session, status, detail.clone());
                record_compound_outcome(status, detail);
            }
            Update::Discovered(result) => tree().update(|s| {
                s.scanning = false;
                s.generation += 1;
                match result {
                    Ok(suites) => {
                        reconcile_results(&suites, &mut s.results);
                        reconcile_results(&suites, &mut s.run_results);
                        s.selected = s
                            .selected
                            .as_ref()
                            .and_then(|id| reconciled_id(&suites, id).map(|(next, _, _)| next));
                        s.expanded_assertion = s.expanded_assertion.take().and_then(|(msg, id)| {
                            reconciled_id(&suites, &id).map(|(next, _, _)| (msg, next))
                        });
                        if let Some((group, targets, mode)) = s.auto_target.take() {
                            if targets.is_empty() {
                                s.auto_target = Some((group, targets, mode));
                            } else {
                                let valid_targets: Vec<_> = targets
                                    .into_iter()
                                    .filter_map(|id| {
                                        reconciled_id(&suites, &id).map(|(next, _, _)| next)
                                    })
                                    .collect();
                                if valid_targets.is_empty() {
                                    s.rerun_pending = false;
                                } else {
                                    s.auto_target = Some((group, valid_targets, mode));
                                }
                            }
                        }
                        s.suites = suites;
                    }
                    Err(e) => {
                        s.suites.clear();
                        s.selected = None;
                        s.expanded_assertion = None;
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
                s.results.insert(result.id.clone(), result.clone());
                s.run_results.insert(result.id.clone(), result);
            }),
            Update::Finished(result) => {
                let mut status = "testing.done";
                let mut debug_session = None;
                let mut detail = None;
                tree().update(|s| {
                    debug_session = s.debug_session.take();
                    s.results.retain(|_, r| r.status != TestStatus::Running);
                    s.run_results.retain(|_, r| r.status != TestStatus::Running);
                    let mut had_error = false;
                    match result {
                        Ok(report) => {
                            s.history.push(&report);
                            s.evidence = report.evidence;
                            for result in report.results {
                                if result.status != TestStatus::Running {
                                    if result.status == TestStatus::Failed && s.selected.is_none() {
                                        s.selected = Some(result.id.clone());
                                    }
                                    s.results.insert(result.id.clone(), result.clone());
                                    s.run_results.insert(result.id.clone(), result);
                                }
                            }
                            s.error = report.errors.join("\n");
                            had_error = !report.errors.is_empty();
                            s.cancelled = report.cancelled || job_cancelled;
                            s.coverage = report.coverage;
                            s.show_coverage = !s.coverage.is_empty();
                        }
                        Err(e) => {
                            if job_cancelled {
                                s.cancelled = true;
                            } else {
                                let message = e.to_string();
                                s.error = if message.is_empty() {
                                    nsh_core::t!("testing.failed")
                                } else {
                                    message
                                };
                                had_error = true;
                            }
                        }
                    }
                    let current_failed = s
                        .run_results
                        .values()
                        .any(|r| r.status == TestStatus::Failed);
                    status = finish_run_status(
                        s.cancelled,
                        had_error || !s.error.is_empty(),
                        current_failed,
                    );
                    if !s.error.is_empty() {
                        detail = Some(s.error.clone());
                    }
                });
                let outcome_detail = detail.clone();
                release_job(debug_session, status, detail);
                record_compound_outcome(status, outcome_detail);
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

fn matching_suite_for_file<'a>(
    suites: &'a [TestSuite],
    full: &std::path::Path,
) -> Option<&'a TestSuite> {
    suites
        .iter()
        .find(|suite| suite.file == full || full.ends_with(&suite.file))
        .or_else(|| {
            suites.iter().find(|suite| {
                suite
                    .file
                    .file_name()
                    .is_some_and(|name| full.file_name() == Some(name))
            })
        })
}

/// Map a live buffer marker onto the canonical Hypium/TestId namespace.
pub(crate) fn gutter_target(full_path: &std::path::Path, marker: &GutterTestMarker) -> TestId {
    let suites = tree().with_untracked(|t| t.suites.clone());
    let matched = matching_suite_for_file(&suites, full_path);
    let (module, fallback_file) = state().with_untracked(|s| {
        let module = s
            .project
            .modules
            .iter()
            .filter(|m| full_path.starts_with(&m.root))
            .max_by_key(|m| m.root.components().count())
            .map(|m| m.name.clone());
        let file = full_path
            .strip_prefix(&s.project.root)
            .unwrap_or(full_path)
            .to_path_buf();
        (module, file)
    });
    let file = matched.map(|s| s.file.clone()).unwrap_or(fallback_file);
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
            file,
            suite: marker.suite.clone(),
            case: None,
            line: Some(marker.line),
        },
        GutterTestKind::Case => TestId {
            module,
            kind,
            file,
            suite: marker.suite.clone(),
            case: Some(marker.name.clone()),
            line: Some(marker.line),
        },
        GutterTestKind::Function => TestId {
            module,
            kind,
            file,
            suite: if marker.suite.is_empty() {
                marker.name.clone()
            } else {
                format!("{}::{}", marker.suite, marker.name)
            },
            case: None,
            line: Some(marker.line),
        },
    }
}

/// Last recorded result for an exact case or aggregated suite status.
pub(crate) fn gutter_status(id: &TestId) -> Option<TestStatus> {
    tree().with(|t| {
        if let Some(exact) = t.results.get(id) {
            return Some(exact.status);
        }
        let matching_suites = t
            .suites
            .iter()
            .filter(|s| {
                s.module == id.module && s.kind == id.kind && s.qualified_name() == id.suite
            })
            .count();
        let same_file = |row_file: &std::path::Path| {
            if !id.file.as_os_str().is_empty() && !row_file.as_os_str().is_empty() {
                row_file == id.file
            } else {
                matching_suites <= 1
            }
        };
        if id.case.is_some() {
            return t
                .results
                .values()
                .filter(|row| {
                    row.id.module == id.module
                        && row.id.kind == id.kind
                        && row.id.suite == id.suite
                        && row.id.case == id.case
                        && same_file(&row.id.file)
                })
                .max_by_key(|row| u8::from(row.id.line == id.line && id.line.is_some()))
                .map(|row| row.status);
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
                && same_file(&row.id.file)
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
    use open_deveco_core::{
        AppServices, ModuleInfo, ModuleKind, ProjectInfo, RunConfigurations, TestCase, TestService,
    };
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

    #[test]
    fn run_outcome_and_retention_helpers_isolate_current_run_from_stale_failures() {
        let mut t = Tree::default();
        assert_eq!(t.current_run_status(), None);
        assert!(!t.has_retained_results());

        let fail_a = TestId {
            module: "entry".into(),
            kind: TestKind::LocalTest,
            suite: "Math".into(),
            case: Some("fails".into()),
            ..Default::default()
        };
        let pass_b = TestId {
            module: "entry".into(),
            kind: TestKind::LocalTest,
            suite: "Math".into(),
            case: Some("adds".into()),
            ..Default::default()
        };
        let fail_res = TestResult {
            id: fail_a.clone(),
            status: TestStatus::Failed,
            duration_ms: Some(4),
            message: "expected 1, got 2".into(),
            location: None,
        };
        let pass_res = TestResult {
            id: pass_b.clone(),
            status: TestStatus::Passed,
            duration_ms: Some(2),
            message: "ran adds".into(),
            location: None,
        };

        // Run A fails.
        t.results.insert(fail_a.clone(), fail_res.clone());
        t.run_results.insert(fail_a.clone(), fail_res);
        assert_eq!(t.current_run_status(), Some("testing.failed"));
        assert!(!t.has_retained_results());
        assert!(!t.is_retained_result(&fail_a));

        // Subsequent single-test pass B clears run_results while retaining A.
        t.run_results.clear();
        t.results.insert(pass_b.clone(), pass_res.clone());
        t.run_results.insert(pass_b.clone(), pass_res);
        assert_eq!(t.current_run_status(), Some("testing.done"));
        assert!(t.has_retained_results());
        assert!(t.is_retained_result(&fail_a));
        assert!(!t.is_retained_result(&pass_b));

        // Errors override passing run_results and cancellation takes precedence over errors.
        t.error = "device offline".into();
        assert_eq!(t.current_run_status(), Some("testing.failed"));
        assert_eq!(finish_run_status(false, true, false), "testing.failed");
        t.cancelled = true;
        assert_eq!(t.current_run_status(), Some("testing.cancelled"));
        assert_eq!(finish_run_status(true, true, true), "testing.cancelled");
        assert_eq!(finish_run_status(false, false, false), "testing.done");
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum MockRunBehavior {
        Normal,
        StreamedFailureOnly,
        ReportErrorsOnly,
        ServiceError,
        WaitCancelReport,
        WaitCancelError,
    }

    struct MultiScopeRunner {
        behavior: Arc<std::sync::Mutex<MockRunBehavior>>,
        fix_fails: Arc<AtomicBool>,
        requests: Arc<std::sync::Mutex<Vec<TestRunRequest>>>,
    }

    impl TestService for MultiScopeRunner {
        fn name(&self) -> &'static str {
            "multi-scope-fixture"
        }

        fn discover(&self, _: &ProjectInfo) -> CoreResult<Vec<TestSuite>> {
            Ok(vec![
                TestSuite {
                    kind: TestKind::LocalTest,
                    module: "entry".into(),
                    name: "Math".into(),
                    file: "entry/src/test/Math.test.ets".into(),
                    line: 1,
                    parents: vec![],
                    skipped: false,
                    cases: vec![
                        TestCase {
                            name: "fails".into(),
                            line: 2,
                            ..Default::default()
                        },
                        TestCase {
                            name: "adds".into(),
                            line: 4,
                            ..Default::default()
                        },
                    ],
                },
                TestSuite {
                    kind: TestKind::LocalTest,
                    module: "entry".into(),
                    name: "Extra".into(),
                    file: "entry/src/test/Extra.test.ets".into(),
                    line: 1,
                    parents: vec![],
                    skipped: false,
                    cases: vec![TestCase {
                        name: "fast".into(),
                        line: 2,
                        ..Default::default()
                    }],
                },
                TestSuite {
                    kind: TestKind::LocalTest,
                    module: "library".into(),
                    name: "Util".into(),
                    file: "library/src/test/Util.test.ets".into(),
                    line: 1,
                    parents: vec![],
                    skipped: false,
                    cases: vec![TestCase {
                        name: "helper".into(),
                        line: 2,
                        ..Default::default()
                    }],
                },
            ])
        }

        fn run(
            &self,
            req: &TestRunRequest,
            cancel: &AtomicBool,
            emit: &mut dyn FnMut(TestEvent),
        ) -> CoreResult<TestRunReport> {
            self.requests.lock().unwrap().push(req.clone());
            let behavior = *self.behavior.lock().unwrap();
            match behavior {
                MockRunBehavior::ServiceError => {
                    return Err(open_deveco_core::CoreError::Internal(
                        "runner crashed".into(),
                    ));
                }
                MockRunBehavior::WaitCancelReport | MockRunBehavior::WaitCancelError => {
                    let deadline = std::time::Instant::now() + Duration::from_secs(5);
                    while !cancel.load(std::sync::atomic::Ordering::Acquire) {
                        if std::time::Instant::now() >= deadline {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    if behavior == MockRunBehavior::WaitCancelError {
                        return Err(open_deveco_core::CoreError::Internal(
                            "killed on stop".into(),
                        ));
                    }
                    return Ok(TestRunReport {
                        cancelled: cancel.load(std::sync::atomic::Ordering::Acquire),
                        ..Default::default()
                    });
                }
                MockRunBehavior::StreamedFailureOnly => {
                    let id = TestId {
                        module: "entry".into(),
                        kind: TestKind::LocalTest,
                        file: "entry/src/test/Math.test.ets".into(),
                        suite: "Math".into(),
                        case: Some("adds".into()),
                        line: Some(4),
                    };
                    emit(TestEvent::Case(TestResult {
                        id,
                        status: TestStatus::Failed,
                        duration_ms: Some(3),
                        message: "streamed failure".into(),
                        location: None,
                    }));
                    return Ok(TestRunReport::default());
                }
                MockRunBehavior::ReportErrorsOnly => {
                    let id = TestId {
                        module: "entry".into(),
                        kind: TestKind::LocalTest,
                        file: "entry/src/test/Math.test.ets".into(),
                        suite: "Math".into(),
                        case: Some("adds".into()),
                        line: Some(4),
                    };
                    let row = TestResult {
                        id,
                        status: TestStatus::Passed,
                        duration_ms: Some(3),
                        message: "ran adds".into(),
                        location: None,
                    };
                    emit(TestEvent::Case(row.clone()));
                    return Ok(TestRunReport {
                        results: vec![row],
                        errors: vec!["device disconnected".into()],
                        ..Default::default()
                    });
                }
                MockRunBehavior::Normal => {}
            }

            let suites = self.discover(&req.project)?;
            let mut report = TestRunReport::default();
            for suite in suites {
                if let Some((module, kind)) = &req.group
                    && (suite.module != *module || suite.kind != *kind)
                {
                    continue;
                }
                let suite_id = suite.id(None);
                for case in &suite.cases {
                    let id = suite.id(Some(case));
                    let matched = req.targets.is_empty()
                        || req.targets.contains(&id)
                        || req.targets.contains(&suite_id);
                    if !matched {
                        continue;
                    }
                    let failed = case.name == "fails"
                        && !self.fix_fails.load(std::sync::atomic::Ordering::Acquire);
                    let row = TestResult {
                        id,
                        status: if failed {
                            TestStatus::Failed
                        } else {
                            TestStatus::Passed
                        },
                        duration_ms: Some(5),
                        message: if failed {
                            "expected 1, got 2".into()
                        } else {
                            format!("ran {}", case.name)
                        },
                        location: None,
                    };
                    emit(TestEvent::Case(row.clone()));
                    report.results.push(row);
                }
            }
            Ok(report)
        }
    }

    #[component]
    fn MultiScopeHarness() -> impl IntoElement {
        crate::projects::test_scope();
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let root = std::path::PathBuf::from("/proj/hypium-358");
        store::seed_project_context(
            root.clone(),
            "Hypium358",
            vec![
                open_deveco_core::ModuleInfo {
                    name: "entry".into(),
                    kind: open_deveco_core::ModuleKind::Entry,
                    root: root.join("entry"),
                    targets: Vec::new(),
                    abilities: Vec::new(),
                    device_types: Vec::new(),
                },
                open_deveco_core::ModuleInfo {
                    name: "library".into(),
                    kind: open_deveco_core::ModuleKind::Har,
                    root: root.join("library"),
                    targets: Vec::new(),
                    abilities: Vec::new(),
                    device_types: Vec::new(),
                },
            ],
        );
        state().update(|s| {
            for file in &mut s.files {
                file.dirty = false;
            }
        });
        open();
        let _timer = set_interval(Duration::from_millis(20), poll);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(
                        text(|| {
                            tree().with(|t| {
                                let names = t
                                    .run_results
                                    .keys()
                                    .filter_map(|id| id.case.as_deref())
                                    .collect::<Vec<_>>()
                                    .join(",");
                                format!("RunScope: [{names}]")
                            })
                        })
                        .test_id("test.run_cases"),
                    )
                    .child(
                        text(|| format!("StatusBar: {}", store::status_message()))
                            .test_id("test.status_bar"),
                    )
                    .child(
                        text(|| {
                            store::notices::history().first().map_or_else(
                                || "Notice: none".into(),
                                |n| format!("Notice: {:?} | {}", n.level, n.message),
                            )
                        })
                        .test_id("test.notice"),
                    ),
            )
            .child(panel::panel())
            .child(crate::controls::floating_context_menu_layer())
    }

    #[test]
    fn single_suite_group_error_and_cancelled_runs_ignore_stale_failures() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        let behavior = Arc::new(std::sync::Mutex::new(MockRunBehavior::Normal));
        let fix_fails = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        set_app_services(AppServices {
            tests: Arc::new(MultiScopeRunner {
                behavior: behavior.clone(),
                fix_fails: fix_fails.clone(),
                requests: requests.clone(),
            }),
            ..original
        });

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            *behavior.lock().unwrap() = MockRunBehavior::Normal;
            fix_fails.store(false, std::sync::atomic::Ordering::Release);
            requests.lock().unwrap().clear();

            let mut cfg =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MultiScopeHarness>());
            cfg.environment.os = nsh_core::platform::Os::MacOs;
            cfg.environment.color_scheme = scheme;
            cfg.viewport = nsh_engine::Size::new(px(1150.), px(640.));
            let mut ui = Headless::start(cfg).unwrap();

            ui.wait_for("text:adds")?;
            ui.wait_for("text:fast")?;
            ui.wait_for("text:helper")?;

            // 1. Run failing test A (`fails`) individually.
            ui.press("id:hypium.run.case.entry.Math.fails")?;
            ui.wait_for("Notice: Error | Failed")?;
            ui.wait_for("RunScope: [fails]")?;
            assert!(ui.screen().shows("StatusBar: Failed"));
            assert!(ui.screen().texts().contains(&"Failed"));
            assert!(ui.screen().enabled("id:hypium.rerun")?);

            // 2. Run passing single test B (`adds`) while A stays failed in retained results.
            ui.press("id:hypium.run.case.entry.Math.adds")?;
            ui.wait_for("Notice: Success | Tests finished")?;
            ui.wait_for("RunScope: [adds]")?;
            assert!(ui.screen().shows("StatusBar: Tests finished"));
            assert!(ui.screen().texts().contains(&"Tests finished"));
            let texts = ui.screen().texts();
            let cur_idx = texts
                .iter()
                .position(|t| *t == "Current run:")
                .expect("Current run label missing");
            let ret_idx = texts
                .iter()
                .position(|t| *t == "Retained total:")
                .expect("Retained total label missing");
            let current_slice = &texts[cur_idx..ret_idx];
            let retained_slice = &texts[ret_idx..];
            assert!(
                current_slice.contains(&"Passed 1") && current_slice.contains(&"Failed 0"),
                "expected passing current-run counts, got {current_slice:?}"
            );
            assert!(
                retained_slice.contains(&"Passed 1") && retained_slice.contains(&"Failed 1"),
                "expected cumulative retained counts, got {retained_slice:?}"
            );
            assert!(ui.screen().enabled("id:hypium.rerun")?);

            // Inspecting retained failed A displays the Previous run marker; B shows Current run result.
            ui.press("text:fails")?;
            ui.wait_for("id:hypium.details.retained")?;
            ui.wait_for("expected 1, got 2")?;
            ui.press("text:adds")?;
            ui.wait_for("ran adds")?;
            ui.wait_for_gone("id:hypium.details.retained", Duration::from_secs(1))?;

            // 3. Suite scope (`Extra`) ignores stale `fails` failure.
            ui.press("id:hypium.run.suite.entry.Extra")?;
            ui.wait_for("RunScope: [fast]")?;
            ui.press("text:fast")?;
            ui.wait_for("ran fast")?;
            assert!(ui.screen().shows("StatusBar: Tests finished"));
            assert!(ui.screen().shows("Notice: Success | Tests finished"));
            assert!(ui.screen().enabled("id:hypium.rerun")?);

            // 4. Group scope (`library · Local Test`) ignores stale `fails` failure.
            ui.press("id:hypium.run.group.library.local")?;
            ui.wait_for("RunScope: [helper]")?;
            ui.press("text:helper")?;
            ui.wait_for("ran helper")?;
            assert!(ui.screen().shows("StatusBar: Tests finished"));
            assert!(ui.screen().shows("Notice: Success | Tests finished"));
            assert!(ui.screen().enabled("id:hypium.rerun")?);

            // 5. Old failed A remains individually re-runnable via Rerun Failed Tests and can pass.
            fix_fails.store(true, std::sync::atomic::Ordering::Release);
            ui.press("id:hypium.rerun")?;
            ui.wait_for("RunScope: [fails]")?;
            ui.wait_for("ran fails")?;
            assert!(ui.screen().shows("StatusBar: Tests finished"));
            assert!(ui.screen().shows("Notice: Success | Tests finished"));
            assert!(!ui.screen().enabled("id:hypium.rerun")?);
            let last_req = requests.lock().unwrap().last().cloned().unwrap();
            assert_eq!(last_req.targets.len(), 1);
            assert_eq!(last_req.targets[0].case.as_deref(), Some("fails"));

            // 6. Streamed-only case failure without report.results marks status Failed.
            *behavior.lock().unwrap() = MockRunBehavior::StreamedFailureOnly;
            ui.press("id:hypium.run")?;
            ui.wait_for("streamed failure")?;
            ui.wait_for("Notice: Error | Failed")?;
            assert!(ui.screen().shows("StatusBar: Failed"));

            // 7. Report errors must show Failed (never Tests finished) even when executed case passed.
            *behavior.lock().unwrap() = MockRunBehavior::ReportErrorsOnly;
            ui.press("id:hypium.run")?;
            ui.wait_for("Notice: Error | Failed · device disconnected")?;
            assert!(ui.screen().shows("StatusBar: Failed"));
            assert!(ui.screen().shows("device disconnected"));

            // 8. Service Err must show Failed (never Tests finished) and surface banner + error notice.
            *behavior.lock().unwrap() = MockRunBehavior::ServiceError;
            ui.press("id:hypium.run")?;
            ui.wait_for("Notice: Error | Failed · internal error: runner crashed")?;
            assert!(ui.screen().shows("StatusBar: Failed"));
            assert!(ui.screen().shows("internal error: runner crashed"));

            // 9. Stopping an active run with Stop must report Tests stopped (never Tests finished).
            *behavior.lock().unwrap() = MockRunBehavior::WaitCancelReport;
            ui.press("id:hypium.run")?;
            ui.wait_for("StatusBar: Running tests…")?;
            assert!(ui.screen().enabled("id:hypium.stop")?);
            ui.press("id:hypium.stop")?;
            ui.wait_for("StatusBar: Tests stopped")?;
            ui.wait_for("Notice: Info | Tests stopped")?;
            assert!(!ui.screen().shows("StatusBar: Tests finished"));
            assert!(ui.screen().texts().contains(&"Tests stopped"));

            // 10. Runner returning Err while job is cancelled still reports Tests stopped.
            *behavior.lock().unwrap() = MockRunBehavior::WaitCancelError;
            ui.press("id:hypium.run")?;
            ui.wait_for("StatusBar: Running tests…")?;
            ui.press("id:hypium.stop")?;
            ui.wait_for("StatusBar: Tests stopped")?;
            ui.wait_for("Notice: Info | Tests stopped")?;
            assert!(!ui.screen().shows("killed on stop"));

            // 11. Esc clears active search filter cleanly.
            ui.type_text("id:hypium.search", "fails")?;
            ui.wait_for_gone("text:adds", Duration::from_secs(1))?;
            ui.press_key("escape")?;
            ui.wait_for("text:adds")?;
        }
        Ok(())
    }

    struct DuplicateFilesRunner {
        exported: Arc<std::sync::Mutex<Vec<TestResult>>>,
        requests: Arc<std::sync::Mutex<Vec<TestRunRequest>>>,
    }

    impl TestService for DuplicateFilesRunner {
        fn name(&self) -> &'static str {
            "duplicate-files-fixture"
        }

        fn discover(&self, _: &ProjectInfo) -> CoreResult<Vec<TestSuite>> {
            Ok(vec![
                TestSuite {
                    kind: TestKind::LocalTest,
                    module: "entry".into(),
                    name: "SharedSuite".into(),
                    file: "entry/src/test/A.test.ets".into(),
                    line: 1,
                    parents: vec![],
                    skipped: false,
                    cases: vec![
                        TestCase {
                            name: "sharedCase".into(),
                            line: 2,
                            ..Default::default()
                        },
                        TestCase {
                            name: "onlyA".into(),
                            line: 4,
                            ..Default::default()
                        },
                    ],
                },
                TestSuite {
                    kind: TestKind::LocalTest,
                    module: "entry".into(),
                    name: "SharedSuite".into(),
                    file: "entry/src/test/B.test.ets".into(),
                    line: 1,
                    parents: vec![],
                    skipped: false,
                    cases: vec![
                        TestCase {
                            name: "sharedCase".into(),
                            line: 2,
                            ..Default::default()
                        },
                        TestCase {
                            name: "onlyB".into(),
                            line: 4,
                            ..Default::default()
                        },
                    ],
                },
            ])
        }

        fn run(
            &self,
            req: &TestRunRequest,
            _: &AtomicBool,
            emit: &mut dyn FnMut(TestEvent),
        ) -> CoreResult<TestRunReport> {
            self.requests.lock().unwrap().push(req.clone());
            let suites = self.discover(&req.project)?;
            let mut report = TestRunReport::default();
            for suite in suites {
                for case in &suite.cases {
                    let id = suite.id(Some(case));
                    let targeted = req.targets.is_empty()
                        || req.targets.contains(&id)
                        || req.targets.contains(&suite.id(None));
                    if !targeted {
                        continue;
                    }
                    let is_b = suite.file.ends_with("B.test.ets");
                    let failed = is_b && case.name == "sharedCase";
                    let row = TestResult {
                        id,
                        status: if failed {
                            TestStatus::Failed
                        } else {
                            TestStatus::Passed
                        },
                        duration_ms: Some(if is_b { 9 } else { 3 }),
                        message: format!("{}:{}", suite.file.display(), case.name),
                        location: Some((suite.file.clone(), case.line, 1)),
                    };
                    emit(TestEvent::Case(row.clone()));
                    report.results.push(row);
                }
            }
            Ok(report)
        }

        fn export_report(
            &self,
            project: &ProjectInfo,
            results: &[TestResult],
            _: open_deveco_core::TestReportFormat,
        ) -> CoreResult<std::path::PathBuf> {
            *self.exported.lock().unwrap() = results.to_vec();
            Ok(project.root.join("build/reports/tests/Hypium-mock.xml"))
        }
    }

    #[component]
    fn DuplicateFilesHarness() -> impl IntoElement {
        crate::projects::test_scope();
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        store::seed_plugin_editor();
        state().update(|s| {
            s.project.name = "DuplicateFiles".into();
            s.project.root = "workspace".into();
            s.project.modules = vec![open_deveco_core::ModuleInfo {
                name: "entry".into(),
                kind: open_deveco_core::ModuleKind::Entry,
                root: "workspace/entry".into(),
                targets: Vec::new(),
                abilities: Vec::new(),
                device_types: Vec::new(),
            }];
            s.files[0].path = "entry/src/test/A.test.ets".into();
            s.files[1].path = "entry/src/test/B.test.ets".into();
            for file in &mut s.files {
                file.dirty = false;
                file.full_path = s.project.root.join(file.path.as_str());
                file.content = Some("describe\nsharedCase\n\nonly\n".into());
            }
        });
        open();
        let _timer = set_interval(Duration::from_millis(20), poll);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                state().with(|s| {
                    let active = s
                        .active_file_index
                        .and_then(|i| s.files.get(i))
                        .map(|f| f.path.as_str())
                        .unwrap_or("");
                    format!("ActiveFile: {active} Cursor: {:?}", s.pending_jump)
                })
            }))
            .child(text(|| {
                format!("TreeError: {}", tree().with(|t| t.error.clone()))
            }))
            .child(text(|| format!("CanExport: {}", can_export())))
            .child(panel::panel())
            .child(crate::controls::floating_context_menu_layer())
    }

    #[test]
    fn same_named_suites_in_two_files_collapse_select_jump_warn_run_and_export_independently()
    -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        let exported = Arc::new(std::sync::Mutex::new(Vec::new()));
        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        set_app_services(AppServices {
            tests: Arc::new(DuplicateFilesRunner {
                exported: exported.clone(),
                requests: requests.clone(),
            }),
            ..original
        });

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            exported.lock().unwrap().clear();
            requests.lock().unwrap().clear();
            let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                DuplicateFilesHarness,
            >());
            cfg.environment.os = nsh_core::platform::Os::MacOs;
            cfg.environment.color_scheme = scheme;
            cfg.viewport = nsh_engine::Size::new(px(1150.), px(640.));
            let mut ui = Headless::start(cfg).unwrap();

            ui.wait_for("text:onlyA")?;
            ui.wait_for("text:onlyB")?;
            ui.wait_for("A.test.ets:1")?;
            ui.wait_for("B.test.ets:1")?;

            // Collapse the second suite independently without collapsing the first suite.
            ui.press("id:hypium.collapse.suite.entry.SharedSuite.1")?;
            ui.wait_for_gone("text:onlyB", Duration::from_secs(1))?;
            assert!(ui.screen().shows("onlyA"));
            assert!(
                ui.screen()
                    .matches("id:hypium.case.entry.SharedSuite.onlyA")?
            );
            assert!(!ui.screen().shows("onlyB"));
            ui.press("id:hypium.collapse.suite.entry.SharedSuite.1")?;
            ui.wait_for("text:onlyB")?;

            // Select case in B.test.ets, verify detail ambiguity hint and jump to B.test.ets.
            ui.press("id:hypium.case.entry.SharedSuite.sharedCase.1")?;
            ui.wait_for("entry/src/test/B.test.ets:2:1")?;
            ui.wait_for("id:hypium.details.ambiguous")?;
            ui.press("id:hypium.source")?;
            ui.wait_for("ActiveFile: entry/src/test/B.test.ets Cursor: Some((1, 0))")?;

            // Attempting filtered run on duplicate case surfaces clear ambiguity warning without spawning runner.
            ui.press("id:hypium.run.case.entry.SharedSuite.sharedCase.1")?;
            ui.wait_for("TreeError: Filtered run cannot isolate \"SharedSuite#sharedCase\" because entry/src/test/A.test.ets:1, entry/src/test/B.test.ets:1 declare the same Hypium name. Run the group instead or rename one declaration.")?;
            assert!(requests.lock().unwrap().is_empty());

            // Group run executes both files; results for A and B stay separate and export cleanly.
            ui.press("id:hypium.run.group.entry.local")?;
            ui.wait_for("entry/src/test/B.test.ets:sharedCase")?;
            ui.wait_for("CanExport: true")?;
            ui.press("id:hypium.case.entry.SharedSuite.sharedCase")?;
            ui.wait_for("entry/src/test/A.test.ets:sharedCase")?;

            ui.press("id:hypium.export.xml")?;
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while exported.lock().unwrap().len() < 4 && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            let exported_ids = exported
                .lock()
                .unwrap()
                .iter()
                .map(|r| (r.id.file.clone(), r.id.case.clone(), r.status))
                .collect::<Vec<_>>();
            assert!(exported_ids.contains(&(
                std::path::PathBuf::from("entry/src/test/A.test.ets"),
                Some("sharedCase".into()),
                TestStatus::Passed
            )));
            assert!(exported_ids.contains(&(
                std::path::PathBuf::from("entry/src/test/B.test.ets"),
                Some("sharedCase".into()),
                TestStatus::Failed
            )));
        }
        Ok(())
    }

    struct RefreshSelectionRunner {
        snapshot: Arc<std::sync::Mutex<Vec<(String, u32)>>>,
    }

    impl TestService for RefreshSelectionRunner {
        fn name(&self) -> &'static str {
            "refresh-selection-fixture"
        }

        fn discover(&self, _: &ProjectInfo) -> CoreResult<Vec<TestSuite>> {
            let cases = self
                .snapshot
                .lock()
                .unwrap()
                .iter()
                .map(|(name, line)| TestCase {
                    name: name.clone(),
                    line: *line,
                    ..Default::default()
                })
                .collect();
            Ok(vec![TestSuite {
                kind: TestKind::LocalTest,
                module: "entry".into(),
                name: "Math".into(),
                file: "entry/src/test/Math.test.ets".into(),
                line: 1,
                parents: vec![],
                skipped: false,
                cases,
            }])
        }

        fn run(
            &self,
            req: &TestRunRequest,
            _: &AtomicBool,
            emit: &mut dyn FnMut(TestEvent),
        ) -> CoreResult<TestRunReport> {
            let suites = self.discover(&req.project)?;
            let mut report = TestRunReport::default();
            for suite in suites {
                for case in &suite.cases {
                    let row = TestResult {
                        id: suite.id(Some(case)),
                        status: if case.name == "B" {
                            TestStatus::Failed
                        } else {
                            TestStatus::Passed
                        },
                        duration_ms: Some(4),
                        message: format!("status for {}", case.name),
                        location: Some((suite.file.clone(), case.line, 1)),
                    };
                    emit(TestEvent::Case(row.clone()));
                    report.results.push(row);
                }
            }
            Ok(report)
        }
    }

    #[component]
    fn RefreshSelectionHarness() -> impl IntoElement {
        crate::projects::test_scope();
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        store::seed_plugin_editor();
        state().update(|s| {
            s.project.name = "RefreshSelection".into();
            s.project.root = std::env::temp_dir().join("open-deveco-refresh-selection");
            s.project.modules = vec![open_deveco_core::ModuleInfo {
                name: "entry".into(),
                kind: open_deveco_core::ModuleKind::Entry,
                root: s.project.root.join("entry"),
                targets: Vec::new(),
                abilities: Vec::new(),
                device_types: Vec::new(),
            }];
            s.files[0].path = "entry/src/test/Math.test.ets".into();
            s.files[0].dirty = false;
            s.files[0].full_path = s.project.root.join("entry/src/test/Math.test.ets");
            s.files[0].content = Some("line1\nline2\nline3\nline4\nline5\nline6\nline7\n".into());
        });
        open();
        let _timer = set_interval(Duration::from_millis(20), poll);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                state().with(|s| format!("Jump: {:?}", s.pending_jump))
            }))
            .child(text(|| {
                format!(
                    "Scanning: {} Running: {}",
                    tree().with(|t| t.scanning),
                    running()
                )
            }))
            .child(panel::panel())
            .child(crate::controls::floating_context_menu_layer())
    }

    #[test]
    fn refresh_reconciles_deleted_renamed_and_shifted_selected_cases() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        let snapshot = Arc::new(std::sync::Mutex::new(vec![
            ("A".to_owned(), 2),
            ("B".to_owned(), 4),
        ]));
        set_app_services(AppServices {
            tests: Arc::new(RefreshSelectionRunner {
                snapshot: snapshot.clone(),
            }),
            ..original
        });

        // Verify defensive Tree::resolved_target rejects a stale deleted case ID even if suites mutated directly.
        let mut stale_tree = Tree {
            suites: vec![TestSuite {
                kind: TestKind::LocalTest,
                module: "entry".into(),
                name: "Math".into(),
                file: "entry/src/test/Math.test.ets".into(),
                line: 1,
                parents: vec![],
                skipped: false,
                cases: vec![TestCase {
                    name: "B".into(),
                    line: 4,
                    ..Default::default()
                }],
            }],
            ..Default::default()
        };
        let stale_a = TestId {
            module: "entry".into(),
            kind: TestKind::LocalTest,
            file: "entry/src/test/Math.test.ets".into(),
            suite: "Math".into(),
            case: Some("A".into()),
            line: Some(2),
        };
        assert!(stale_tree.resolved_target(&stale_a).is_none());
        stale_tree.selected = Some(stale_a);
        assert!(
            stale_tree
                .selected
                .as_ref()
                .and_then(|id| stale_tree.resolved_target(id))
                .is_none()
        );

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            *snapshot.lock().unwrap() = vec![("A".to_owned(), 2), ("B".to_owned(), 4)];
            let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                RefreshSelectionHarness,
            >());
            cfg.environment.os = nsh_core::platform::Os::MacOs;
            cfg.environment.color_scheme = scheme;
            cfg.viewport = nsh_engine::Size::new(px(1150.), px(640.));
            let mut ui = Headless::start(cfg).unwrap();

            ui.wait_for("text:A")?;
            ui.wait_for("text:B")?;

            // Run both cases, then select A and confirm its detail and line 2 source link.
            ui.press("id:hypium.run")?;
            ui.wait_for("status for B")?;
            ui.wait_for("Scanning: false Running: false")?;
            ui.press("id:hypium.case.entry.Math.A")?;
            ui.wait_for("Math › A")?;
            ui.wait_for("entry/src/test/Math.test.ets:2:1")?;
            ui.wait_for("status for A")?;

            // Delete A and move B up to line 2; refresh must drop stale A details and keep B at line 2.
            *snapshot.lock().unwrap() = vec![("B".to_owned(), 2)];
            ui.press("id:hypium.refresh")?;
            ui.wait_for_gone("text:A", Duration::from_secs(1))?;
            ui.wait_for("Scanning: false Running: false")?;
            ui.wait_for_gone("id:hypium.source", Duration::from_secs(1))?;
            assert!(!ui.screen().shows("Math › A"));
            assert!(!ui.screen().shows("entry/src/test/Math.test.ets:1:1"));
            assert!(ui.screen().selected("id:hypium.console")?);

            // B remains selectable with preserved failure details and updated line 2 jump target.
            ui.press("id:hypium.case.entry.Math.B")?;
            ui.wait_for("Math › B")?;
            ui.wait_for("entry/src/test/Math.test.ets:2:1")?;
            ui.wait_for("status for B")?;

            // Shifting valid case B down to line 6 preserves selection, result, and updates jump line.
            *snapshot.lock().unwrap() = vec![("B".to_owned(), 6)];
            ui.press("id:hypium.refresh")?;
            ui.wait_for("entry/src/test/Math.test.ets:6:1")?;
            ui.wait_for("Scanning: false Running: false")?;
            assert!(ui.screen().shows("Math › B"));
            assert!(ui.screen().shows("status for B"));
            ui.press("id:hypium.source")?;
            ui.wait_for("Jump: Some((5, 0))")?;

            // Renaming selected case B clears stale details cleanly without jumping to suite line 1.
            *snapshot.lock().unwrap() = vec![("B_renamed".to_owned(), 6)];
            ui.press("id:hypium.refresh")?;
            ui.wait_for("text:B_renamed")?;
            ui.wait_for("Scanning: false Running: false")?;
            ui.wait_for_gone("id:hypium.source", Duration::from_secs(1))?;
            assert!(!ui.screen().shows("Math › B"));
            assert!(!ui.screen().shows("entry/src/test/Math.test.ets:1:1"));
            assert!(ui.screen().selected("id:hypium.console")?);

            ui.press("id:hypium.case.entry.Math.B_renamed")?;
            ui.wait_for("Math › B_renamed")?;
            ui.wait_for("entry/src/test/Math.test.ets:6:1")?;
        }
        Ok(())
    }

    struct CoverageScopeRunner {
        suites: Arc<std::sync::Mutex<Vec<TestSuite>>>,
        requests: Arc<std::sync::Mutex<Vec<TestRunRequest>>>,
    }

    impl TestService for CoverageScopeRunner {
        fn name(&self) -> &'static str {
            "coverage-scope-fixture"
        }

        fn discover(&self, _: &ProjectInfo) -> CoreResult<Vec<TestSuite>> {
            Ok(self.suites.lock().unwrap().clone())
        }

        fn run(
            &self,
            req: &TestRunRequest,
            _: &AtomicBool,
            emit: &mut dyn FnMut(TestEvent),
        ) -> CoreResult<TestRunReport> {
            self.requests.lock().unwrap().push(req.clone());
            let mut report = TestRunReport::default();
            for suite in self.discover(&req.project)? {
                if req.group.is_none()
                    && req.targets.is_empty()
                    && suite.kind == TestKind::OhosInstrumentTest
                {
                    continue;
                }
                for case in &suite.cases {
                    let id = suite.id(Some(case));
                    if !req.targets.is_empty() && !req.targets.contains(&id) {
                        continue;
                    }
                    let row = TestResult {
                        id,
                        status: TestStatus::Passed,
                        duration_ms: Some(3),
                        message: format!("covered {}", case.name),
                        location: Some((suite.file.clone(), case.line, 1)),
                    };
                    emit(TestEvent::Case(row.clone()));
                    report.results.push(row);
                }
            }
            Ok(report)
        }
    }

    fn local_fixture_suite() -> TestSuite {
        TestSuite {
            kind: TestKind::LocalTest,
            module: "entry".into(),
            name: "LocalSuite".into(),
            file: "entry/src/test/LocalSuite.test.ets".into(),
            line: 1,
            parents: vec![],
            skipped: false,
            cases: vec![TestCase {
                name: "onLocal".into(),
                line: 2,
                ..Default::default()
            }],
        }
    }

    fn instrument_fixture_suite() -> TestSuite {
        TestSuite {
            kind: TestKind::OhosInstrumentTest,
            module: "entry".into(),
            name: "DeviceSuite".into(),
            file: "entry/src/ohosTest/DeviceSuite.test.ets".into(),
            line: 1,
            parents: vec![],
            skipped: false,
            cases: vec![TestCase {
                name: "onDevice".into(),
                line: 2,
                ..Default::default()
            }],
        }
    }

    #[component]
    fn CoverageScopeHarness() -> impl IntoElement {
        crate::projects::test_scope();
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        let root = std::env::temp_dir().join("open-deveco-coverage-scope");
        state().update(|s| {
            s.project.name = "CoverageScope".into();
            s.project.root = root.clone();
            s.project.modules = vec![open_deveco_core::ModuleInfo {
                name: "entry".into(),
                kind: open_deveco_core::ModuleKind::Entry,
                root: root.join("entry"),
                targets: Vec::new(),
                abilities: Vec::new(),
                device_types: Vec::new(),
            }];
            s.files.clear();
        });
        open();
        let _timer = set_interval(Duration::from_millis(20), poll);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!(
                    "Scanning: {} Running: {}",
                    tree().with(|t| t.scanning),
                    running()
                )
            }))
            .child(
                crate::controls::button()
                    .test_id("hypium.test-invoke-run-coverage")
                    .child(text("Invoke run_coverage"))
                    .on_press(run_coverage),
            )
            .child(panel::panel())
            .child(crate::controls::floating_context_menu_layer())
    }

    #[test]
    fn toolbar_coverage_scopes_to_local_tests_and_explains_device_only_projects()
    -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        let suites = Arc::new(std::sync::Mutex::new(vec![
            local_fixture_suite(),
            instrument_fixture_suite(),
        ]));
        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        set_app_services(AppServices {
            tests: Arc::new(CoverageScopeRunner {
                suites: suites.clone(),
                requests: requests.clone(),
            }),
            ..original
        });

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            *suites.lock().unwrap() = vec![local_fixture_suite(), instrument_fixture_suite()];
            requests.lock().unwrap().clear();

            let mut cfg =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<CoverageScopeHarness>());
            cfg.environment.os = nsh_core::platform::Os::MacOs;
            cfg.environment.color_scheme = scheme;
            cfg.viewport = nsh_engine::Size::new(px(1150.), px(620.));
            let mut ui = Headless::start(cfg).unwrap();

            // 1. Mixed project: toolbar Run Local Tests with Coverage excludes device tests,
            // while DeviceSuite row retains its explicit Run Instrument Test with Coverage action.
            ui.wait_for("text:LocalSuite")?;
            ui.wait_for("text:DeviceSuite")?;
            ui.wait_for("Scanning: false Running: false")?;
            assert!(ui.screen().enabled("id:hypium.cover")?);
            assert!(!ui.screen().layout("id:hypium.cover")?.unwrap().clipped);
            let mixed_label = ui
                .screen()
                .accessibility(Some("id:hypium.cover"))?
                .and_then(|node| node.label)
                .unwrap_or_default();
            assert!(
                mixed_label.contains("Run Local Tests with Coverage"),
                "mixed toolbar label={mixed_label}"
            );
            assert!(
                mixed_label.contains("excludes device tests"),
                "mixed toolbar label={mixed_label}"
            );

            let local_row_label = ui
                .screen()
                .accessibility(Some("id:hypium.cover.suite.entry.LocalSuite"))?
                .and_then(|node| node.label)
                .unwrap_or_default();
            let device_row_label = ui
                .screen()
                .accessibility(Some("id:hypium.cover.suite.entry.DeviceSuite"))?
                .and_then(|node| node.label)
                .unwrap_or_default();
            assert_eq!(local_row_label, "Run Tests with Coverage");
            assert_eq!(device_row_label, "Run Instrument Test with Coverage");

            ui.press("id:hypium.cover")?;
            ui.wait_until(
                "mixed local coverage finished",
                Duration::from_secs(2),
                |_| requests.lock().unwrap().len() == 1,
            )?;
            ui.wait_for("Scanning: false Running: false")?;
            {
                let reqs = requests.lock().unwrap();
                assert!(reqs[0].coverage);
                assert!(reqs[0].group.is_none());
                assert!(reqs[0].targets.is_empty());
            }

            // 2. Local-only project: toolbar Run Local Tests with Coverage stays enabled with local label.
            *suites.lock().unwrap() = vec![local_fixture_suite()];
            ui.press("id:hypium.refresh")?;
            ui.wait_for_gone("text:DeviceSuite", Duration::from_secs(1))?;
            ui.wait_for("Scanning: false Running: false")?;
            assert!(ui.screen().enabled("id:hypium.cover")?);
            let local_only_label = ui
                .screen()
                .accessibility(Some("id:hypium.cover"))?
                .and_then(|node| node.label)
                .unwrap_or_default();
            assert_eq!(local_only_label, "Run Local Tests with Coverage");

            ui.press("id:hypium.cover")?;
            ui.wait_until(
                "local-only coverage finished",
                Duration::from_secs(2),
                |_| requests.lock().unwrap().len() == 2,
            )?;
            ui.wait_for("Scanning: false Running: false")?;
            {
                let reqs = requests.lock().unwrap();
                assert!(reqs[1].coverage);
                assert!(reqs[1].group.is_none());
                assert!(reqs[1].targets.is_empty());
            }

            // 3. Device-only project: toolbar is disabled with explicit explanation and never runs/installs,
            // while InstrumentTest row action remains enabled and dispatches the explicit device target.
            *suites.lock().unwrap() = vec![instrument_fixture_suite()];
            ui.press("id:hypium.refresh")?;
            ui.wait_for("text:DeviceSuite")?;
            ui.wait_for_gone("text:LocalSuite", Duration::from_secs(1))?;
            ui.wait_for("Scanning: false Running: false")?;
            assert!(!ui.screen().enabled("id:hypium.cover")?);
            let device_only_label = ui
                .screen()
                .accessibility(Some("id:hypium.cover"))?
                .and_then(|node| node.label)
                .unwrap_or_default();
            assert_eq!(
                device_only_label,
                "Toolbar coverage runs local tests only. Run coverage from an Instrument Test suite or case row instead."
            );

            assert!(ui.press("id:hypium.cover").is_err());
            ui.press("id:hypium.test-invoke-run-coverage")?;
            assert_eq!(
                requests.lock().unwrap().len(),
                2,
                "disabled toolbar coverage must not trigger or install device tests"
            );

            assert!(
                ui.screen()
                    .enabled("id:hypium.cover.case.entry.DeviceSuite.onDevice")?
            );
            ui.press("id:hypium.cover.case.entry.DeviceSuite.onDevice")?;
            ui.wait_until(
                "explicit device case coverage ran",
                Duration::from_secs(2),
                |_| requests.lock().unwrap().len() == 3,
            )?;
            ui.wait_for("Scanning: false Running: false")?;
            {
                let reqs = requests.lock().unwrap();
                assert!(reqs[2].coverage);
                assert_eq!(
                    reqs[2].targets,
                    vec![instrument_fixture_suite().id(Some(&instrument_fixture_suite().cases[0]))]
                );
            }
        }
        Ok(())
    }

    fn run_config_suite(
        module: &str,
        kind: TestKind,
        file: &str,
        name: &str,
        cases: &[(&str, u32)],
    ) -> TestSuite {
        TestSuite {
            module: module.into(),
            kind,
            file: file.into(),
            name: name.into(),
            line: 1,
            parents: Vec::new(),
            skipped: false,
            cases: cases
                .iter()
                .map(|(name, line)| TestCase {
                    name: (*name).into(),
                    line: *line,
                    ..Default::default()
                })
                .collect(),
        }
    }

    fn run_config_suites() -> Vec<TestSuite> {
        vec![
            run_config_suite(
                "entry",
                TestKind::LocalTest,
                "entry/src/test/Cart.test.ets",
                "CartSuite",
                &[("addsItem", 2), ("removesItem", 4)],
            ),
            run_config_suite(
                "entry",
                TestKind::OhosInstrumentTest,
                "entry/src/ohosTest/Device.test.ets",
                "DeviceSuite",
                &[("connects", 2)],
            ),
            run_config_suite(
                "library",
                TestKind::LocalTest,
                "library/src/test/Lib.test.ets",
                "LibSuite",
                &[("helper", 2)],
            ),
            run_config_suite(
                "library",
                TestKind::OhosInstrumentTest,
                "library/src/ohosTest/LibDevice.test.ets",
                "LibDeviceSuite",
                &[("deviceHelper", 2)],
            ),
            run_config_suite(
                "entry",
                TestKind::LocalTest,
                "entry/src/test/A.test.ets",
                "DupSuite",
                &[("shared", 2)],
            ),
            run_config_suite(
                "entry",
                TestKind::LocalTest,
                "entry/src/test/B.test.ets",
                "DupSuite",
                &[("shared", 2)],
            ),
        ]
    }

    struct ConfiguredRunRunner {
        suites: Arc<Vec<TestSuite>>,
        requests: Arc<std::sync::Mutex<Vec<TestRunRequest>>>,
    }

    impl TestService for ConfiguredRunRunner {
        fn name(&self) -> &'static str {
            "configured-run-fixture"
        }

        fn discover(&self, _: &ProjectInfo) -> CoreResult<Vec<TestSuite>> {
            Ok((*self.suites).clone())
        }

        fn run(
            &self,
            req: &TestRunRequest,
            _: &AtomicBool,
            _: &mut dyn FnMut(TestEvent),
        ) -> CoreResult<TestRunReport> {
            self.requests.lock().unwrap().push(req.clone());
            Ok(TestRunReport::default())
        }
    }

    fn run_configuration(
        kind: RunConfigurationKind,
        module: &str,
        filter: &str,
    ) -> RunConfiguration {
        RunConfiguration {
            kind,
            module_name: module.into(),
            test_filter: filter.into(),
            ..Default::default()
        }
    }

    #[component]
    fn ConfiguredRunHarness() -> impl IntoElement {
        crate::projects::test_scope();
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let root = std::env::temp_dir().join("open-deveco-configured-run");
        let configs = vec![
            run_configuration(
                RunConfigurationKind::LocalTest,
                "entry",
                "CartSuite#addsItem",
            ),
            run_configuration(
                RunConfigurationKind::OhosTest,
                "library",
                "LibDeviceSuite#deviceHelper",
            ),
            run_configuration(RunConfigurationKind::LocalTest, "entry", ""),
            run_configuration(
                RunConfigurationKind::LocalTest,
                "entry",
                "CartSuite#missingItem",
            ),
            run_configuration(RunConfigurationKind::LocalTest, "entry", "DupSuite#shared"),
            run_configuration(RunConfigurationKind::LocalTest, "entry", "#addsItem"),
        ];
        state().update(|s| {
            s.project.root = root.clone();
            s.project.name = "ConfiguredRun".into();
            s.project.modules = vec![
                ModuleInfo {
                    name: "entry".into(),
                    kind: ModuleKind::Entry,
                    root: root.join("entry"),
                    targets: Vec::new(),
                    abilities: Vec::new(),
                    device_types: Vec::new(),
                },
                ModuleInfo {
                    name: "library".into(),
                    kind: ModuleKind::Har,
                    root: root.join("library"),
                    targets: Vec::new(),
                    abilities: Vec::new(),
                    device_types: Vec::new(),
                },
            ];
            s.profiles = RunConfigurations {
                items: configs,
                active: 0,
            };
            s.selected_device_id = Some("device".into());
            for file in &mut s.files {
                file.dirty = false;
            }
        });
        tree().update(|t| {
            t.scanning = false;
            t.suites = run_config_suites();
            t.error.clear();
        });
        let _timer = set_interval(Duration::from_millis(20), poll);
        view()
            .size_full()
            .flex_col()
            .child(
                crate::controls::button()
                    .test_id("configured-run-local")
                    .on_press(|| {
                        state().update(|s| s.profiles.active = 0);
                        crate::store::trigger_run();
                    })
                    .child(text("Run Local")),
            )
            .child(
                crate::controls::button()
                    .test_id("configured-run-device")
                    .on_press(|| {
                        state().update(|s| s.profiles.active = 1);
                        crate::store::trigger_run();
                    })
                    .child(text("Run Device")),
            )
            .child(
                crate::controls::button()
                    .test_id("configured-run-group")
                    .on_press(|| {
                        state().update(|s| s.profiles.active = 2);
                        crate::store::trigger_run();
                    })
                    .child(text("Run Group")),
            )
            .child(
                crate::controls::button()
                    .test_id("configured-run-unmatched")
                    .on_press(|| {
                        state().update(|s| s.profiles.active = 3);
                        crate::store::trigger_run();
                    })
                    .child(text("Run Unmatched")),
            )
            .child(
                crate::controls::button()
                    .test_id("configured-run-ambiguous")
                    .on_press(|| {
                        state().update(|s| s.profiles.active = 4);
                        crate::store::trigger_run();
                    })
                    .child(text("Run Ambiguous")),
            )
            .child(
                crate::controls::button()
                    .test_id("configured-run-invalid")
                    .on_press(|| {
                        state().update(|s| s.profiles.active = 5);
                        crate::store::trigger_run();
                    })
                    .child(text("Run Invalid")),
            )
            .child(
                crate::controls::button()
                    .test_id("configured-run-panel-all")
                    .on_press(|| {
                        state().update(|s| s.profiles.active = 0);
                        crate::store::testing::run_all();
                    })
                    .child(text("Run Panel All")),
            )
            .child(text(|| {
                format!("Error: {}", tree().with(|t| t.error.clone()))
            }))
            .child(text(|| format!("Status: {}", store::status_message())))
            .child(text(|| format!("Running: {}", running())))
    }

    #[test]
    fn run_configurations_pass_group_kind_and_filter_without_widening() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        let suites = Arc::new(run_config_suites());
        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        set_app_services(AppServices {
            tests: Arc::new(ConfiguredRunRunner {
                suites: suites.clone(),
                requests: requests.clone(),
            }),
            ..original
        });

        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ConfiguredRunHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.viewport = nsh_engine::Size::new(px(900.), px(620.));
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("id:configured-run-local")?;

        // Local Test config limited to entry and one case only requests that target.
        ui.press("id:configured-run-local")?;
        ui.wait_until("local configured run", Duration::from_secs(3), |screen| {
            requests.lock().unwrap().len() == 1 && screen.shows("Running: false")
        })?;
        {
            let reqs = requests.lock().unwrap();
            assert_eq!(
                reqs[0].group,
                Some(("entry".to_owned(), TestKind::LocalTest))
            );
            assert_eq!(
                reqs[0].targets,
                vec![TestId {
                    module: "entry".into(),
                    kind: TestKind::LocalTest,
                    suite: "CartSuite".into(),
                    case: Some("addsItem".into()),
                    ..Default::default()
                }]
            );
            assert_eq!(reqs[0].product, "default");
            assert!(!reqs[0].coverage);
        }

        // OHOS Test config only requests the instrument group in its module.
        ui.press("id:configured-run-device")?;
        ui.wait_until("device configured run", Duration::from_secs(3), |screen| {
            requests.lock().unwrap().len() == 2 && screen.shows("Running: false")
        })?;
        {
            let reqs = requests.lock().unwrap();
            assert_eq!(
                reqs[1].group,
                Some(("library".to_owned(), TestKind::OhosInstrumentTest))
            );
            assert_eq!(
                reqs[1].targets,
                vec![TestId {
                    module: "library".into(),
                    kind: TestKind::OhosInstrumentTest,
                    suite: "LibDeviceSuite".into(),
                    case: Some("deviceHelper".into()),
                    ..Default::default()
                }]
            );
        }

        // Empty filter runs the selected group without widening to the whole project.
        ui.press("id:configured-run-group")?;
        ui.wait_until("group configured run", Duration::from_secs(3), |screen| {
            requests.lock().unwrap().len() == 3 && screen.shows("Running: false")
        })?;
        {
            let reqs = requests.lock().unwrap();
            assert_eq!(
                reqs[2].group,
                Some(("entry".to_owned(), TestKind::LocalTest))
            );
            assert!(reqs[2].targets.is_empty());
        }

        // Unmatched, ambiguous and invalid filters report errors and never start the service.
        ui.press("id:configured-run-unmatched")?;
        ui.wait_for("text:/No matching tests for filter/")?;
        assert_eq!(requests.lock().unwrap().len(), 3);

        ui.press("id:configured-run-ambiguous")?;
        ui.wait_for("text:/Filtered run cannot isolate/")?;
        assert_eq!(requests.lock().unwrap().len(), 3);

        ui.press("id:configured-run-invalid")?;
        ui.wait_for("text:/Invalid test filter/")?;
        assert_eq!(requests.lock().unwrap().len(), 3);

        // The test panel's Run All still requests the whole discovered suite set.
        ui.press("id:configured-run-panel-all")?;
        ui.wait_until("panel run all", Duration::from_secs(3), |screen| {
            requests.lock().unwrap().len() == 4 && screen.shows("Running: false")
        })?;
        {
            let reqs = requests.lock().unwrap();
            assert!(reqs[3].group.is_none());
            assert!(reqs[3].targets.is_empty());
        }
        Ok(())
    }

    #[test]
    fn run_configuration_filter_parses_suite_and_case_and_rejects_malformed_values() {
        assert_eq!(parse_test_filter("   "), Ok(None));
        assert_eq!(
            parse_test_filter(" CartSuite "),
            Ok(Some(("CartSuite".into(), None)))
        );
        assert_eq!(
            parse_test_filter("CartSuite#addsItem"),
            Ok(Some(("CartSuite".into(), Some("addsItem".into()))))
        );
        for invalid in [
            "#addsItem",
            "CartSuite#",
            "CartSuite##addsItem",
            "-CartSuite",
            "CartSuite#-addsItem",
            "CartSuite #addsItem",
            "CartSuite#adds>Item",
        ] {
            assert_eq!(parse_test_filter(invalid), Err(()), "filter={invalid:?}");
        }
    }
}
