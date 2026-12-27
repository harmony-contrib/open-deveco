//! Results are scoped to one authorization snapshot. Never open a path
//! supplied by a runner directly. Resolve it against the current project.
use super::{coverage, launch_operation, launch_tool, tool_running};
use crate::{
    controls::{button, secondary_button, secondary_icon_button},
    i18n::tr,
    icons::Lucide,
    services::app_services,
    store,
};
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::plugin::{
    ChangeKind, CoverageFile, TestRequest, TestStatus, ToolAction, ToolReport,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

const IMPORTED_COVERAGE_ID: &str = "open-deveco.coverage.imported";

#[derive(Default, Clone)]
struct Last(Option<Arc<(ToolAction, ToolReport)>>);

#[derive(Default, Clone)]
struct LastCoverage(Option<Arc<(ToolAction, ToolReport)>>);

#[derive(Default, Clone, Copy)]
struct CoverageFocus(bool);

#[derive(Default, Clone)]
struct Watch {
    runner: Option<(u64, String)>,
    pending: bool,
}

pub(super) fn watching(action: &ToolAction) -> bool {
    crate::projects::local::<Watch>().with(|w| {
        w.runner
            .as_ref()
            .is_some_and(|(generation, id)| action.generation == *generation && action.id == *id)
    })
}

pub(super) fn stop_watch() {
    crate::projects::local::<Watch>().set(Watch::default());
}

pub(crate) fn test_document_saved(generation: u64, event: &str) {
    if crate::projects::local::<Watch>().with_untracked(|w| w.runner.is_none()) {
        return;
    }
    if let Some(current) = live()
        && current.0.generation == generation
        && watching(&current.0)
        && current.0.discovery_events.iter().any(|id| id == event)
    {
        crate::projects::local::<Watch>().update(|w| w.pending = true);
        flush_watch();
    }
}

// Coalesce saves while an earlier request is running. Refresh only the
// displayed report, never a local process or a retired plugin.
pub(super) fn flush_watch() {
    if !crate::projects::local::<Watch>().with_untracked(|w| w.pending) || tool_running() {
        return;
    }
    crate::projects::local::<Watch>().update(|w| w.pending = false);
    if let Some(current) = live()
        && watching(&current.0)
        && !current.0.discovery_events.is_empty()
    {
        super::start(current.0.clone(), TestRequest::Discover, true);
    }
}

fn merge_case(previous: &mut ToolReport, incoming: ToolReport, suite: &str, name: &str) -> bool {
    let (ToolReport::Tests { cases }, ToolReport::Tests { cases: mut updates }) =
        (previous, incoming)
    else {
        return false;
    };
    if updates.len() != 1 || updates[0].suite != suite || updates[0].name != name {
        return false;
    }
    let Some(target) = cases
        .iter_mut()
        .find(|c| c.suite == suite && c.name == name)
    else {
        return false;
    };
    *target = updates.remove(0);
    true
}

pub(super) fn publish(action: ToolAction, operation: &TestRequest, report: ToolReport) {
    if let TestRequest::RunCase { suite, name } = operation {
        crate::projects::local::<Last>().update(|last| {
            if let Some(current) = last.0.as_mut()
                && current.0.id == action.id
                && current.0.generation == action.generation
            {
                let (_, previous) = Arc::make_mut(current);
                if !merge_case(previous, report, suite, name) {
                    log::warn!("Test result no longer matches the selected case");
                }
            }
        });
    } else {
        if !watching(&action) || matches!(report, ToolReport::Coverage { .. }) {
            stop_watch();
        }
        let snapshot = Arc::new((action, report));
        if matches!(snapshot.1, ToolReport::Coverage { .. }) {
            crate::projects::local::<LastCoverage>().set(LastCoverage(Some(snapshot.clone())));
        }
        crate::projects::local::<CoverageFocus>().set(CoverageFocus(false));
        crate::projects::local::<Last>().set(Last(Some(snapshot)));
    }
}

pub(super) fn clear_coverage() {
    crate::projects::local::<LastCoverage>().set(LastCoverage::default());
    if current_coverage().is_some() {
        crate::projects::local::<Last>().set(Last::default());
    }
}

pub(super) fn reset_coverage_view() {
    crate::projects::local::<LastCoverage>().set(LastCoverage::default());
    crate::projects::local::<CoverageFocus>().set(CoverageFocus(false));
}

pub(crate) fn open_coverage_report() {
    crate::projects::local::<CoverageFocus>().set(CoverageFocus(true));
    store::state().update(|s| s.open_tool(store::BottomTab::Reports));
}

pub(crate) fn coverage_view_visible() -> bool {
    store::BottomTab::Reports.visible()
        && store::active_bottom_tab() == store::BottomTab::Reports
        && (crate::projects::local::<CoverageFocus>().with(|f| f.0) || current_coverage().is_some())
}

pub(super) fn is_imported(action: &ToolAction) -> bool {
    action.id == IMPORTED_COVERAGE_ID
}

pub(super) fn publish_imported_coverage(title: String, files: Vec<CoverageFile>) {
    let action = ToolAction {
        id: IMPORTED_COVERAGE_ID.into(),
        title: if title.is_empty() {
            nsh_core::t!("coverage.title").to_string()
        } else {
            title
        },
        point: "coverage.import".into(),
        generation: crate::plugins::catalog().generation,
        debugger: false,
        test_cases: false,
        test_coverage: false,
        coverage_only: false,
        test_debug: None,
        discovery_events: vec![],
    };
    crate::projects::local::<LastCoverage>().set(LastCoverage(Some(Arc::new((
        action.clone(),
        ToolReport::Coverage {
            files: files.clone(),
        },
    )))));
    crate::projects::local::<CoverageFocus>().set(CoverageFocus(false));
    crate::projects::local::<Last>().set(Last(Some(Arc::new((
        action,
        ToolReport::Coverage { files },
    )))));
}

pub(super) fn clear_imported_coverage() {
    let last_cov = crate::projects::local::<LastCoverage>();
    if last_cov.with_untracked(|value| value.0.as_ref().is_some_and(|v| is_imported(&v.0))) {
        last_cov.set(LastCoverage::default());
    }
    let last = crate::projects::local::<Last>();
    if last.with_untracked(|value| value.0.as_ref().is_some_and(|v| is_imported(&v.0))) {
        last.set(Last::default());
    }
}

pub(super) fn current_coverage() -> Option<Arc<(ToolAction, ToolReport)>> {
    crate::projects::local::<Last>()
        .with(|v| v.0.clone())
        .filter(|v| matches!(v.1, ToolReport::Coverage { .. }))
}

pub(super) fn live() -> Option<Arc<(ToolAction, ToolReport)>> {
    let value = crate::projects::local::<Last>().with(|v| v.0.clone())?;
    if crate::plugins::catalog().generation != value.0.generation
        || store::current_screen() != store::AppScreen::Workspace
    {
        return None;
    }
    if is_imported(&value.0) {
        return Some(value);
    }
    let root = store::current_project_root();
    app_services()
        .plugin_tools
        .actions(&root)
        .iter()
        .any(|current| current.generation == value.0.generation && current.id == value.0.id)
        .then_some(value)
}

pub(crate) fn has_report() -> bool {
    live().is_some()
}

pub(super) fn navigate(action: &ToolAction, file: &str, line: u32, diff: bool) {
    if live().is_none_or(|v| v.0.id != action.id || v.0.generation != action.generation) {
        return;
    }
    let item = store::state().with(|s| {
        s.files
            .iter()
            .enumerate()
            .find(|(_, f)| {
                f.full_path
                    .strip_prefix(&s.project.root)
                    .is_ok_and(|p| p == std::path::Path::new(file))
            })
            .map(|(i, f)| (i, f.full_path.clone()))
    });
    if let Some((idx, path)) = item {
        if diff {
            crate::plugins::vcs::compare(idx);
        } else {
            store::open_diagnostic_location(path, line, 1);
        }
        return;
    }
    if !diff {
        let root = store::current_project_root();
        let candidate = root.join(file);
        let inside = root.canonicalize().ok().is_some_and(|root| {
            candidate
                .canonicalize()
                .ok()
                .is_some_and(|path| path.starts_with(&root) && path.is_file())
        });
        if inside {
            store::open_diagnostic_location(candidate, line, 1);
            return;
        }
    }
    store::set_status_custom(nsh_core::t!("plugin_tools.file_missing"));
}

struct Row<'a> {
    label: String,
    case: Option<(&'a str, &'a str)>,
    detail: &'a str,
    state: &'static str,
    file: Option<&'a str>,
    line: u32,
    diff: bool,
    change: Option<&'a open_deveco_core::plugin::VcsChange>,
}

fn groups(report: &ToolReport, failures: bool) -> BTreeMap<String, Vec<Row<'_>>> {
    let mut groups = BTreeMap::<String, Vec<Row>>::new();
    match report {
        ToolReport::Coverage { .. } => (),
        ToolReport::Tests { cases } => {
            for case in cases {
                if failures && case.status != TestStatus::Failed {
                    continue;
                }
                let key = match case.status {
                    TestStatus::Discovered => "plugin_tools.discovered",
                    TestStatus::Passed => "plugin_tools.passed",
                    TestStatus::Failed => "plugin_tools.failed_case",
                    TestStatus::Skipped => "plugin_tools.skipped",
                };
                let mut label = case.name.clone();
                if let Some(ms) = case.duration_ms {
                    label.push_str(&format!("  ·  {ms} ms"));
                }
                if let Some(file) = &case.file {
                    label.push_str(&format!("  ·  {file}:{}", case.line.unwrap_or(1)));
                }
                groups.entry(case.suite.clone()).or_default().push(Row {
                    label,
                    case: Some((&case.suite, &case.name)),
                    detail: &case.message,
                    state: key,
                    file: case.file.as_deref(),
                    line: case.line.unwrap_or(1),
                    diff: false,
                    change: None,
                });
            }
        }
        ToolReport::Changes { changes } => {
            for change in changes {
                let key = match change.status {
                    ChangeKind::Modified => "plugin_tools.modified",
                    ChangeKind::Added => "plugin_tools.added",
                    ChangeKind::Deleted => "plugin_tools.deleted",
                    ChangeKind::Renamed => "plugin_tools.renamed",
                    ChangeKind::Copied => "plugin_tools.copied",
                    ChangeKind::Conflicted => "plugin_tools.conflicted",
                    ChangeKind::Untracked => "plugin_tools.untracked",
                    ChangeKind::Ignored => "plugin_tools.ignored",
                };
                let group = if change.staged {
                    "plugin_tools.staged"
                } else {
                    "plugin_tools.unstaged"
                };
                let label = change
                    .previous
                    .as_ref()
                    .map_or_else(|| change.path.clone(), |p| format!("{p} → {}", change.path));
                groups.entry(nsh_core::t!(group)).or_default().push(Row {
                    label,
                    case: None,
                    detail: &change.message,
                    state: key,
                    file: (change.status != ChangeKind::Deleted).then_some(&change.path),
                    line: 1,
                    diff: change.status != ChangeKind::Untracked,
                    change: Some(change),
                });
            }
        }
    }
    groups
}

fn row_view(action: &ToolAction, row: Row<'_>, debuggers: &[ToolAction]) -> impl IntoElement {
    let mut line = view()
        .w_full()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap_2();
    let status = row.state;
    let front = button()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .hover(|s| s.bg(|| theme().accent))
        .child(
            text(tr(status))
                .text_size(px(12.0))
                .text_color(move || match status {
                    "plugin_tools.failed_case" | "plugin_tools.conflicted" => theme().destructive,
                    "plugin_tools.passed" => crate::theme::success(),
                    _ => theme().ring,
                }),
        )
        .child(
            text(SharedString::from(row.label))
                .truncate()
                .text_size(px(12.5))
                .text_color(|| theme().foreground),
        );
    if let Some(path) = row.file {
        let key = action.clone();
        let file = path.to_owned();
        line = line.child(front.on_press(move || navigate(&key, &file, row.line, false)));
        if row.diff {
            let key = action.clone();
            let file = path.to_owned();
            line = line.child(secondary_button(tr("plugin_tools.compare"), move || {
                navigate(&key, &file, 1, true)
            }));
        }
    } else {
        line = line.child(front);
    }
    if let Some(change) = row.change {
        line = line.child(crate::plugins::vcs::file_actions(action, change));
    }
    if let Some((suite, name)) = row.case {
        if action.test_cases {
            let key = action.clone();
            let select = TestRequest::RunCase {
                suite: suite.into(),
                name: name.into(),
            };
            line = line.child(
                secondary_icon_button(Lucide::Play, tr("plugin_tools.run_case"), move || {
                    launch_operation(key.clone(), select.clone());
                })
                .disabled(tool_running),
            );
        }
        for debugger in debuggers.iter().filter(|tool| {
            tool.generation == action.generation
                && tool.test_debug.as_ref().is_some_and(|binding| {
                    binding.runner == action.id && binding.suite == suite && binding.name == name
                })
        }) {
            let key = debugger.clone();
            let title = SharedString::from(format!(
                "{} · {}",
                nsh_core::t!("plugin_tools.debug_case"),
                key.title
            ));
            line = line.child(
                secondary_icon_button(Lucide::Bug, title, move || {
                    launch_tool(key.clone());
                })
                .disabled(tool_running),
            );
        }
    }
    let mut result = view().flex_col().w_full().child(line);
    if !row.detail.is_empty() {
        result = result.child(
            text(SharedString::from(row.detail.to_owned()))
                .px_3()
                .text_size(px(12.0))
                .text_color(|| theme().muted_foreground),
        );
    }
    result
}

#[derive(Clone)]
struct Snapshot(Option<Arc<(ToolAction, ToolReport)>>);
impl PartialEq for Snapshot {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

pub(crate) fn report_panel() -> impl IntoElement {
    let current = computed(|| {
        if crate::projects::local::<CoverageFocus>().with(|f| f.0) {
            return Snapshot(crate::projects::local::<LastCoverage>().with(|v| v.0.clone()));
        }
        Snapshot(live())
    });
    dynamic(move || {
        let Some(snapshot) = current.get().0 else {
            return coverage::empty().into_element();
        };
        if let ToolReport::Coverage { files } = &snapshot.1 {
            return coverage::panel(&snapshot.0, files);
        }
        report_view(snapshot).into_element()
    })
}

fn report_view(snapshot: Arc<(ToolAction, ToolReport)>) -> impl IntoElement {
    // A filter can hide an entire suite. Its disclosure belongs to the
    // report snapshot, not to any particular subset of the rows.
    let filter = signal(false);
    let collapsed = signal(BTreeSet::<String>::new());
    dynamic(move || {
        let (action, report) = snapshot.as_ref();
        let replay = action.clone();
        let mut header = crate::panels::panel_toolbar()
            .child(crate::controls::tool_title(
                store::BottomTab::Reports.icon(),
                SharedString::from(action.title.clone()),
            ))
            .child(view().flex_1());
        if let ToolReport::Changes { changes } = report {
            header = header.child(crate::plugins::vcs::report_actions(action, changes));
        }
        if let ToolReport::Tests { cases } = report {
            if action.test_coverage {
                let runner = action.clone();
                header = header.child(
                    secondary_button(tr("coverage.run"), move || {
                        store::run_coverage(runner.clone())
                    })
                    .disabled(tool_running),
                );
            }
            let n = cases
                .iter()
                .filter(|c| c.status == TestStatus::Failed)
                .count();
            header = header
                .child(
                    text(SharedString::from(format!(
                        "{}  {n}/{}",
                        nsh_core::t!("plugin_tools.failed_case"),
                        cases.len()
                    )))
                    .text_size(px(12.0)),
                )
                .child(
                    secondary_button(
                        tr(if filter.get() {
                            "plugin_tools.all"
                        } else {
                            "plugin_tools.failures"
                        }),
                        move || filter.update(|f| *f = !*f),
                    )
                    .test_id("reports.filter"),
                );
        }
        header = header.child(
            secondary_icon_button(Lucide::RefreshCw, tr("plugin_tools.rerun"), move || {
                launch_tool(replay.clone())
            })
            .disabled(tool_running),
        );
        header = header.child(crate::panels::hide_tool());
        let mut body = view().p_2().w_full().flex_col().gap_1();
        let debuggers = app_services()
            .plugin_tools
            .actions(&untracked(store::current_project_root))
            .into_iter()
            .filter(|tool| tool.debugger && tool.test_debug.is_some())
            .collect::<Vec<_>>();
        let grouped = groups(report, filter.get());
        if grouped.is_empty() {
            body = body.child(text(tr("plugin_tools.no_results")));
        }
        if !action.discovery_events.is_empty() {
            let runner = action.clone();
            body = body.child(secondary_button(
                tr(if watching(action) {
                    "plugin_tools.stop_watch"
                } else {
                    "plugin_tools.watch"
                }),
                move || {
                    if watching(&runner) {
                        stop_watch();
                    } else {
                        crate::projects::local::<Watch>().set(Watch {
                            runner: Some((runner.generation, runner.id.clone())),
                            pending: false,
                        });
                    }
                },
            ));
        }
        for (group, rows) in grouped {
            let label = format!("{group}  ({})", rows.len());
            let group = stored(group);
            let open = move || collapsed.with(|s| group.with(|name| !s.contains(name.as_str())));
            body = body.child(
                button()
                    .w_full()
                    .px_1()
                    .py_1()
                    .rounded(px(4.0))
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .hover(|s| s.bg(|| theme().accent))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(|| theme().ring))
                    .test_id("reports.group")
                    .expanded(move || Some(open()))
                    .on_press(move || {
                        collapsed.update(|groups| {
                            group.with(|name| {
                                if !groups.remove(name.as_str()) {
                                    groups.insert(name.clone());
                                }
                            })
                        })
                    })
                    .child(crate::controls::lucide_icon(
                        move || {
                            if open() {
                                Lucide::ChevronDown
                            } else {
                                Lucide::ChevronRight
                            }
                        },
                        13.0,
                        || color(theme().muted_foreground),
                    ))
                    .child(
                        text(SharedString::from(label))
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD),
                    ),
            );
            let mut list = view().w_full().pl_3().flex_col().gap_1();
            for row in rows {
                list = list.child(row_view(action, row, &debuggers));
            }
            body = body.child(list.style_when(move || !open(), |s| s.hidden()));
        }
        view()
            .flex_col()
            .w_full()
            .flex_1()
            .min_h(px(0.0))
            .child(header)
            .child(scroll().w_full().flex_1().min_h(px(0.0)).child(body))
            .into_element()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn TestReport() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let action = ToolAction {
            id: "suite".into(),
            title: "Suite".into(),
            point: "test.runner".into(),
            generation: 1,
            debugger: false,
            test_cases: false,
            test_coverage: false,
            coverage_only: false,
            test_debug: None,
            discovery_events: vec![],
        };
        let report = serde_json::from_value(serde_json::json!({
            "kind":"tests",
            "cases":[
                {"suite":"alpha","name":"first","status":"passed"},
                {"suite":"beta","name":"second","status":"failed"},
            ]
        }))
        .unwrap();
        view()
            .size_full()
            .flex_col()
            .child(report_view(Arc::new((action, report))))
    }

    #[test]
    fn filtering_a_suite_out_and_back_preserves_its_disclosure() -> Result<(), String> {
        let cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TestReport>());
        let mut app = nsh_testing::Headless::start(cfg).unwrap();
        let first = "id:reports.group >> nth=0";
        app.wait_for(first)?;
        app.press(first)?;
        assert_eq!(
            app.screen().accessibility_state(first)?.expanded,
            Some(false)
        );
        app.press("id:reports.filter")?;
        assert_eq!(app.screen().count("id:reports.group")?, 1);
        assert_eq!(
            app.screen().accessibility_state(first)?.expanded,
            Some(true)
        );
        app.press("id:reports.filter")?;
        assert_eq!(app.screen().count("id:reports.group")?, 2);
        assert_eq!(
            app.screen().accessibility_state(first)?.expanded,
            Some(false)
        );
        Ok(())
    }

    #[test]
    fn rerun_keeps_other_suites_and_only_replaces_the_selected_case() {
        let tests = |rows: serde_json::Value| {
            serde_json::from_value::<ToolReport>(
                serde_json::json!({"kind": "tests", "cases": rows}),
            )
            .unwrap()
        };
        let mut tree = tests(serde_json::json!([
            {"suite":"one","name":"same","status":"failed"},
            {"suite":"two","name":"same","status":"discovered"}
        ]));
        let update = tests(serde_json::json!([{"suite":"two","name":"same","status":"passed"}]));
        assert!(!merge_case(&mut tree, update.clone(), "one", "same"));
        assert!(merge_case(&mut tree, update, "two", "same"));
        assert_eq!(groups(&tree, true).len(), 1);
        let all = groups(&tree, false);
        assert_eq!(all["one"][0].state, "plugin_tools.failed_case");
        assert_eq!(all["two"][0].state, "plugin_tools.passed");
    }
}
