//! A report belongs to its producing workspace and authorization generation.
//! A stale run keeps its rerun button but cannot navigate or paint the editor.
use super::{results, run_coverage, tool_running};
use crate::{
    controls::{button, lucide_icon, secondary_button, secondary_icon_button},
    i18n::tr,
    icons::Lucide,
    store,
};
use nsh_base::{
    ButtonElement,
    editor::{EditorDecoration, EditorGutterMark, EditorPosition, EditorRange},
    theme,
};
use nsh_core::{
    file_dialog::{FileFilter, OpenDialog},
    prelude::*,
};
use open_deveco_core::plugin::{
    CoverageCount, CoverageFile, CoverageImportError, CoverageSummary, ToolAction, ToolReport,
};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Default)]
struct Tracking {
    initialized: bool,
    stale: bool,
    hidden: bool,
}

pub(in crate::store) fn invalidate_coverage() {
    let signal = crate::projects::local::<Tracking>();
    // Runners can generate build artifacts while collecting. A watcher
    // event cannot invalidate a report which has not been published yet.
    if signal.with_untracked(|s| s.initialized && !s.stale) && results::current_coverage().is_some()
    {
        signal.update(|s| s.stale = true);
    }
}

fn lookup<'a>(files: &'a [CoverageFile], path: &str) -> Option<&'a CoverageFile> {
    let name = path.replace('\\', "/");
    files
        .binary_search_by(|file| file.path.cmp(&name))
        .ok()
        .map(|i| &files[i])
}

#[derive(Clone, Default)]
struct ImportNotice {
    message: String,
    warning: bool,
}

#[derive(Clone, Default)]
struct ImportState {
    request: u64,
    importing: bool,
    error: Option<String>,
    notice: Option<ImportNotice>,
}

fn import_state() -> Signal<ImportState> {
    crate::projects::local::<ImportState>()
}

pub(crate) fn importing() -> bool {
    import_state().with(|s| s.importing)
}

fn activate() {
    let tracking = crate::projects::local::<Tracking>();
    let first = tracking.with_untracked(|s| !s.initialized);
    tracking.set(Tracking {
        initialized: true,
        ..Default::default()
    });
    if first {
        crate::plugins::app_owner().run(|| {
            effect(|| {
                let Some(snapshot) = results::current_coverage() else {
                    return;
                };
                let ToolReport::Coverage { files } = &snapshot.1 else {
                    return;
                };
                if crate::plugins::catalog().generation != snapshot.0.generation
                    || store::current_screen() != store::AppScreen::Workspace
                {
                    results::clear_coverage();
                    return;
                }
                if store::state().with(|s| {
                    s.open_tabs
                        .iter()
                        .filter_map(|&idx| s.files.get(idx))
                        .any(|f| f.dirty && lookup(files, &f.path).is_some())
                }) {
                    invalidate_coverage();
                }
            });
        });
    }
}

pub(super) fn begin() {
    results::clear_coverage();
    import_state().set(ImportState::default());
    activate();
}

pub(super) fn reset() {
    import_state().set(ImportState::default());
    crate::projects::local::<Tracking>().set(Tracking::default());
    results::clear_imported_coverage();
}

fn error_message(error: &CoverageImportError) -> String {
    match error {
        CoverageImportError::UnsupportedFormat => {
            nsh_core::t!("coverage.import_unsupported")
        }
        CoverageImportError::EmptyReport => nsh_core::t!("coverage.import_empty_report"),
        CoverageImportError::InvalidReport(_) => nsh_core::t!("coverage.import_invalid"),
        CoverageImportError::Unreadable(_) => nsh_core::t!("coverage.import_unreadable"),
        CoverageImportError::NoMatchingSources => nsh_core::t!("coverage.import_no_sources"),
        CoverageImportError::Unavailable => nsh_core::t!("coverage.import_unavailable"),
    }
    .to_string()
}

pub(crate) fn import_report() {
    if tool_running() || importing() {
        return;
    }
    let root = store::current_project_root();
    if root.as_os_str().is_empty() {
        return;
    }
    crate::plugins::app_owner().run(move || {
        spawn(async move {
            let dialog = OpenDialog::files()
                .title(nsh_core::t!("coverage.import_title"))
                .button_label(nsh_core::t!("modals.ok"))
                .filter(FileFilter::new(
                    nsh_core::t!("coverage.import_filter"),
                    ["info", "lcov", "json", "xml"],
                ));
            let picked = pick_paths(dialog).await;
            if root != store::current_project_root() {
                return;
            }
            match picked {
                Ok(Some(paths)) => {
                    if let Some(path) = paths.into_iter().next() {
                        import_file(root, path);
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    log::warn!("Cannot open the coverage report dialog: {error}");
                    import_state().update(|s| {
                        s.importing = false;
                        s.error = Some(nsh_core::t!("coverage.import_unreadable").to_string());
                        s.notice = None;
                    });
                }
            }
        });
    });
}

fn import_file(root: PathBuf, path: PathBuf) {
    if tool_running() || importing() {
        return;
    }
    let project = store::state().with_untracked(|s| s.project.clone());
    let service = crate::services::app_services().tests;
    let token = {
        let state = import_state();
        let token = state.with_untracked(|s| s.request).wrapping_add(1);
        state.update(|s| {
            s.request = token;
            s.importing = true;
            s.error = None;
            s.notice = None;
        });
        token
    };
    let title = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned();
    crate::plugins::background_task(
        move |_| Ok(service.import_coverage(&project, &path)),
        move |result| {
            let state = import_state();
            if root != store::current_project_root() || state.with_untracked(|s| s.request != token)
            {
                return;
            }
            state.update(|s| s.importing = false);
            match result {
                Ok(Ok(imported)) => {
                    let count = imported.files.len();
                    let unmapped = imported.unmapped.len();
                    results::publish_imported_coverage(title, imported.files);
                    activate();
                    let message = if unmapped == 0 {
                        nsh_core::t!("coverage.imported", count = count)
                    } else {
                        nsh_core::t!(
                            "coverage.imported_partial",
                            count = count,
                            unmapped = unmapped
                        )
                    };
                    state.update(|s| {
                        s.error = None;
                        s.notice = Some(ImportNotice {
                            message,
                            warning: unmapped > 0,
                        });
                    });
                    store::state().update(|s| s.open_tool(crate::store::BottomTab::Reports));
                }
                Ok(Err(error)) => {
                    log::warn!("Coverage import failed: {error}");
                    state.update(|s| {
                        s.error = Some(error_message(&error));
                        s.notice = None;
                    });
                }
                Err(error) => {
                    log::warn!("Coverage import worker failed: {error}");
                    state.update(|s| {
                        s.error = Some(nsh_core::t!("coverage.import_failed").to_string());
                        s.notice = None;
                    });
                }
            }
        },
    );
}

pub(in crate::store) fn marks(file: &CoverageFile, line_count: usize) -> Vec<EditorDecoration> {
    // The same line can be executed while a branch or nested function was missed.
    let mut state = BTreeMap::<u32, u8>::new();
    let mut include = |line: u32, hit: bool, miss: bool| {
        if line > 0 && line as usize <= line_count {
            *state.entry(line - 1).or_default() |= u8::from(hit) | (u8::from(miss) << 1);
        }
    };
    for l in &file.lines {
        include(l.line, l.hits > 0, l.hits == 0);
    }
    for b in &file.branches {
        include(b.line, b.covered > 0, b.covered < b.total);
    }
    for f in &file.functions {
        include(f.line, f.hits > 0, f.hits == 0);
    }
    let mut runs = Vec::<(u32, u32, u8)>::new();
    for (line, value) in state {
        if let Some((_, end, previous)) = runs.last_mut()
            && *end + 1 == line
            && *previous == value
        {
            *end = line;
        } else {
            runs.push((line, line, value));
        }
    }
    runs.into_iter()
        .map(|(start, end, value)| {
            let mut gutter = EditorGutterMark::default();
            gutter.class = Some(
                match value {
                    1 => "bg-green-500",
                    2 => "bg-red-500",
                    _ => "bg-amber-400",
                }
                .into(),
            );
            let mut mark = EditorDecoration::default();
            mark.range = EditorRange::new(
                EditorPosition::new(start, 0),
                EditorPosition::new(end, u32::from(start != end)),
            );
            mark.gutter = Some(gutter);
            mark
        })
        .collect()
}

pub(crate) fn coverage_decorations(
    split: impl Into<store::GroupId>,
) -> Memo<Vec<EditorDecoration>> {
    let split = split.into();
    // Cursor moves change the store too. Index the source only for a changed buffer.
    let buffer = computed(move || {
        let idx = store::pane_file_index(split)?;
        let file = store::plugin_file(idx)?;
        (!file.dirty).then_some((file.path, file.content?))
    });
    computed(move || {
        if crate::projects::local::<Tracking>().with(|s| s.stale || s.hidden) {
            return vec![];
        }
        let Some(snapshot) = results::current_coverage() else {
            return vec![];
        };
        let Some((name, content)) = buffer.get() else {
            return vec![];
        };
        if crate::plugins::catalog().generation != snapshot.0.generation {
            return vec![];
        }
        let ToolReport::Coverage { files } = &snapshot.1 else {
            return vec![];
        };
        lookup(files, &name)
            .map(|file| marks(file, content.lines().count()))
            .unwrap_or_default()
    })
}

fn rate(count: CoverageCount) -> String {
    if count.total == 0 {
        return nsh_core::t!("coverage.none");
    }
    format!(
        "{:.1}%  {}/{}",
        count.covered as f64 * 100.0 / count.total as f64,
        count.covered,
        count.total
    )
}

const COUNTER_WIDTH: f32 = 106.;
fn counters(summary: CoverageSummary) -> impl IntoElement {
    let mut row = view().flex_row().items_center().gap_2();
    for count in [summary.lines, summary.branches, summary.functions] {
        row = row.child(
            text(SharedString::from(rate(count)))
                .w(px(COUNTER_WIDTH))
                .text_size(px(12.))
                .text_color(move || {
                    if count.total == 0 {
                        theme().muted_foreground
                    } else if count.covered == count.total {
                        crate::theme::success()
                    } else if count.covered == 0 {
                        theme().destructive
                    } else {
                        theme().foreground
                    }
                }),
        );
    }
    row
}

fn import_feedback() -> impl IntoElement {
    let state = import_state();
    dynamic(move || {
        let (error, notice) = state.with(|s| (s.error.clone(), s.notice.clone()));
        if let Some(error) = error {
            return view()
                .w_full()
                .px_3()
                .pt_2()
                .child(crate::panels::error_banner(move || {
                    SharedString::from(error.clone())
                }))
                .into_element();
        }
        if let Some(ImportNotice { message, warning }) = notice {
            return view()
                .w_full()
                .px_3()
                .pt_2()
                .child(
                    text(SharedString::from(message))
                        .text_size(px(11.5))
                        .text_color(move || {
                            if warning {
                                theme().destructive
                            } else {
                                theme().muted_foreground
                            }
                        }),
                )
                .into_element();
        }
        view().into_element()
    })
}

fn import_toolbar_button() -> ButtonElement {
    secondary_icon_button(Lucide::Upload, tr("coverage.import"), import_report)
        .test_id("coverage.import.toolbar")
        .disabled(|| tool_running() || importing())
}

fn empty_body() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .p_6()
        .child(lucide_icon(Lucide::ChartNoAxesColumn, 30., || {
            color(theme().muted_foreground)
        }))
        .child(
            text(tr("coverage.empty_title"))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.)),
        )
        .child(
            text(tr("coverage.empty_hint"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground)
                .text_center(),
        )
        .child(
            crate::controls::primary_icon_button(
                Lucide::Upload,
                tr("coverage.import_ci"),
                import_report,
            )
            .test_id("coverage.import.empty")
            .disabled(|| tool_running() || importing()),
        )
        .child(when(importing, || {
            text(tr("coverage.importing"))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground)
        }))
}

pub(super) fn empty() -> AnyElement {
    view()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .child(
            crate::panels::panel_toolbar()
                .child(crate::controls::tool_title(
                    crate::store::BottomTab::Reports.icon(),
                    tr("coverage.title"),
                ))
                .child(view().flex_1())
                .child(import_toolbar_button())
                .child(crate::panels::hide_tool()),
        )
        .child(import_feedback())
        .child(empty_body())
        .into_element()
}

const PAGE: usize = 40;
pub(super) fn panel(action: &ToolAction, files: &[CoverageFile]) -> AnyElement {
    let imported = results::is_imported(action);
    let mut heading = crate::panels::panel_toolbar()
        .child(crate::controls::tool_title(
            crate::store::BottomTab::Reports.icon(),
            tr("coverage.title"),
        ))
        .child(
            text(SharedString::from(action.title.clone()))
                .truncate()
                .flex_1()
                .text_size(px(12.)),
        )
        .child(import_toolbar_button());
    if !imported {
        let rerun = action.clone();
        heading = heading.child(
            secondary_icon_button(Lucide::RefreshCw, tr("plugin_tools.rerun"), move || {
                run_coverage(rerun.clone())
            })
            .disabled(tool_running),
        );
    }
    heading = heading.child(crate::panels::hide_tool());
    let mut body = view()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .child(heading)
        .child(import_feedback());
    let tracking = crate::projects::local::<Tracking>();
    // Hiding gutter decorations must not remount the report and its controls.
    let stale = computed(move || tracking.with(|s| s.stale));
    if stale.get() {
        return body
            .child(text(tr("coverage.stale")).p_3().text_size(px(12.)))
            .into_element();
    }
    if files.is_empty() {
        return body.child(empty_body()).into_element();
    }
    let filter = signal(false);
    let pages = [signal(0usize), signal(0usize)];
    let mut labels = view()
        .w_full()
        .px_3()
        .flex_row()
        .items_center()
        .gap_2()
        .child(text(tr("coverage.file")).flex_1().text_size(px(12.)));
    for label in ["coverage.lines", "coverage.branches", "coverage.functions"] {
        labels = labels.child(
            text(tr(label))
                .w(px(COUNTER_WIDTH))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD),
        );
    }
    let summary = CoverageSummary::of(files);
    let action = action.clone();
    let rows: Vec<_> = files
        .iter()
        .map(|f| (f.path.clone(), f.summary(), f.target_line().unwrap_or(1)))
        .collect();
    body = body
        .child(
            view()
                .px_3()
                .py_1()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(secondary_button(
                    move || {
                        tr(if tracking.with(|s| s.hidden) {
                            "coverage.show"
                        } else {
                            "coverage.hide"
                        })()
                    },
                    move || tracking.update(|s| s.hidden = !s.hidden),
                ))
                .child(secondary_button(
                    move || {
                        SharedString::from(nsh_core::t!(if filter.get() {
                            "plugin_tools.all"
                        } else {
                            "coverage.misses"
                        }))
                    },
                    move || filter.update(|v| *v = !*v),
                ))
                .child(
                    text(tr("coverage.legend"))
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(labels)
        .child(
            view()
                .w_full()
                .px_3()
                .py_1()
                .flex_row()
                .items_center()
                .gap_2()
                .bg(|| theme().accent)
                .child(
                    text(tr("coverage.total"))
                        .flex_1()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(counters(summary)),
        );
    body.child(dynamic(move || {
        let misses = filter.get();
        let visible: Vec<_> = rows
            .iter()
            .filter(|(_, s, _)| {
                !misses
                    || [s.lines, s.branches, s.functions]
                        .iter()
                        .any(|n| n.covered < n.total)
            })
            .collect();
        let mut list = view().w_full().flex_col();
        if visible.is_empty() {
            list = list.child(text(tr("plugin_tools.no_results")).p_2());
        }
        let page = pages[usize::from(misses)];
        let index = page.get();
        for (path, summary, line) in visible.iter().skip(index * PAGE).take(PAGE).copied() {
            let runner = action.clone();
            let file = path.clone();
            let name = path.rsplit('/').next().unwrap_or(path);
            let line = *line;
            list = list.child(
                button()
                    .flex_row()
                    .w_full()
                    .items_center()
                    .px_3()
                    .py_1()
                    .gap_2()
                    .hover(|s| s.bg(|| theme().accent))
                    .tooltip(crate::controls::hint_tooltip(SharedString::from(
                        path.clone(),
                    )))
                    .on_press(move || {
                        if !crate::projects::local::<Tracking>().with_untracked(|s| s.stale) {
                            results::navigate(&runner, &file, line, false);
                        }
                    })
                    .child(
                        text(SharedString::from(name.to_owned()))
                            .truncate()
                            .flex_1()
                            .text_size(px(12.)),
                    )
                    .child(counters(*summary)),
            );
        }
        let mut content = view()
            .w_full()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .child(scroll().flex_1().min_h(px(0.)).w_full().child(list));
        let pages = visible.len().div_ceil(PAGE);
        if pages > 1 {
            content = content.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .child(
                        secondary_button(tr("coverage.previous"), move || {
                            page.update(|i| *i = i.saturating_sub(1))
                        })
                        .disabled(index == 0),
                    )
                    .child(text(format!("{} / {pages}", index + 1)))
                    .child(
                        secondary_button(tr("coverage.next"), move || page.update(|i| *i += 1))
                            .disabled(index + 1 >= pages),
                    ),
            );
        }
        content.into_element()
    }))
    .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        i18n::{LanguageOption, init_i18n},
        plugins,
        services::{app_services, set_app_services},
    };
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, TestService,
        plugin::{CoverageImport, TestRequest, ToolRequest, ToolResult, ToolService},
    };
    use serde_json::json;
    use std::{
        path::Path,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };

    fn sample(hits: u64) -> ToolReport {
        serde_json::from_value(json!({"kind":"coverage","files":[
            {"path":"active.ets","lines":[{"line":1,"hits":1},{"line":2,"hits":hits}],
             "branches":[{"line":1,"covered":1,"total":2}],"functions":[{"line":1,"name":"test","hits":2}]},
            {"path":"inactive.rs","lines":[{"line":1,"hits":1}]}
        ]})).unwrap()
    }

    fn runner() -> ToolAction {
        ToolAction {
            id: "fake.coverage".into(),
            title: "Suite".into(),
            point: "test.runner".into(),
            generation: app_services().plugins.catalog().generation,
            debugger: false,
            test_cases: false,
            test_coverage: true,
            coverage_only: false,
            test_debug: None,
            discovery_events: vec![],
        }
    }

    struct Tools(AtomicUsize);
    impl ToolService for Tools {
        fn actions(&self, _: &Path) -> Vec<ToolAction> {
            vec![runner()]
        }
        fn run(&self, request: ToolRequest) -> Result<ToolResult, String> {
            assert_eq!(request.operation, TestRequest::Coverage);
            Ok(ToolResult::Report(sample(
                self.0.fetch_add(1, Ordering::Relaxed) as u64,
            )))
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
        plugins::initialize();
        store::seed_plugin_editor();
        store::state().update(|s| {
            s.project.root = "workspace".into();
            for file in &mut s.files {
                file.full_path = s.project.root.join(file.path.as_str());
            }
            s.files[0].content = Some("first\nsecond".into());
        });
        let gutter = coverage_decorations(false);
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .on_press(|| run_coverage(runner()))
                    .child(text("Collect")),
            )
            .child(
                button()
                    .on_press(|| store::update_active_content("edited".into()))
                    .child(text("Change file")),
            )
            .child(text(move || format!("Marks {}", gutter.get().len())))
            .child(text(|| {
                store::state()
                    .with(|s| format!("Cursor {:?} {:?}", s.active_file_index, s.pending_jump))
            }))
            .child(results::report_panel())
    }

    #[test]
    fn coverage_navigates_filters_refreshes_and_retires_on_edit() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            plugin_tools: Arc::new(Tools(AtomicUsize::new(0))),
            ..original
        });
        let mut ui = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(980.), px(580.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>())
        })
        .expect("coverage");
        ui.wait_for("Collect")?;
        ui.press("Collect")?;
        ui.wait_for("Marks 2")?;
        ui.wait_for("66.7%  2/3")?;
        ui.press("Hide markers")?;
        ui.wait_for("Marks 0")?;
        ui.press("Show markers")?;
        ui.wait_for("Marks 2")?;
        ui.press("inactive.rs")?;
        ui.wait_for("Cursor Some(1) Some((0, 0))")?;
        ui.wait_for("Marks 1")?;
        ui.press("Show incomplete only")?;
        ui.wait_for_gone("inactive.rs", std::time::Duration::from_secs(1))?;
        ui.press("Hide markers")?;
        ui.wait_for("Marks 0")?;
        assert_eq!(ui.screen().count("text:inactive.rs")?, 0);
        ui.press("Show markers")?;
        assert_eq!(ui.screen().count("text:inactive.rs")?, 0);
        ui.press("active.ets")?;
        ui.wait_for("Marks 2")?;
        ui.press("Run again")?;
        ui.wait_for("100.0%  3/3")?;
        ui.press("Change file")?;
        ui.wait_for("Marks 0")?;
        ui.wait_for("Source files changed. Save your changes and rerun to refresh coverage.")
    }

    #[component]
    fn PagedCoverage() -> impl IntoElement {
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        let files = (0..=PAGE)
            .map(|index| {
                serde_json::from_value::<CoverageFile>(json!({
                    "path": format!("file{index:02}.ets"),
                    "lines": [{"line": 1, "hits": 0}]
                }))
                .unwrap()
            })
            .collect::<Vec<_>>();
        view()
            .size_full()
            .flex_col()
            .child(dynamic(move || panel(&runner(), &files)))
    }

    #[test]
    fn coverage_remembers_each_page_when_toggling_markers_and_filters() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(980.), px(480.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PagedCoverage>())
        })
        .unwrap();
        app.wait_for("1 / 2")?;
        app.press("Next")?;
        app.wait_for("2 / 2")?;
        app.press("Hide markers")?;
        app.wait_for("Show markers")?;
        app.wait_for("2 / 2")?;
        app.press("Show incomplete only")?;
        app.wait_for("1 / 2")?;
        app.press("Show all")?;
        app.wait_for("2 / 2")
    }

    struct Importer {
        run: Arc<AtomicUsize>,
        discover: Arc<AtomicUsize>,
        imports: Arc<AtomicUsize>,
    }

    impl TestService for Importer {
        fn name(&self) -> &'static str {
            "coverage-import-fixture"
        }
        fn discover(
            &self,
            _: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::TestSuite>> {
            self.discover.fetch_add(1, Ordering::Relaxed);
            Ok(Vec::new())
        }
        fn run(
            &self,
            _: &open_deveco_core::TestRunRequest,
            _: &std::sync::atomic::AtomicBool,
            _: &mut dyn FnMut(open_deveco_core::TestEvent),
        ) -> open_deveco_core::CoreResult<open_deveco_core::TestRunReport> {
            self.run.fetch_add(1, Ordering::Relaxed);
            Ok(Default::default())
        }
        fn import_coverage(
            &self,
            _: &open_deveco_core::ProjectInfo,
            report: &Path,
        ) -> Result<CoverageImport, CoverageImportError> {
            self.imports.fetch_add(1, Ordering::Relaxed);
            let fixture = |hits: u64| -> Vec<CoverageFile> {
                let ToolReport::Coverage { files } = sample(hits) else {
                    unreachable!()
                };
                files
            };
            match report.file_name().and_then(|name| name.to_str()) {
                Some("good.info") => Ok(CoverageImport {
                    files: fixture(0),
                    unmapped: Vec::new(),
                }),
                Some("good2.info") => Ok(CoverageImport {
                    files: fixture(1),
                    unmapped: Vec::new(),
                }),
                Some("partial.json") => Ok(CoverageImport {
                    files: fixture(1),
                    unmapped: vec!["/ci/generated/missing.ets".into()],
                }),
                Some("bad.info") => Err(CoverageImportError::UnsupportedFormat),
                Some("empty.info") => Err(CoverageImportError::EmptyReport),
                Some("invalid.info") => Err(CoverageImportError::InvalidReport("bad".into())),
                Some("unreadable.info") => Err(CoverageImportError::Unreadable("denied".into())),
                Some("unmapped.info") => Err(CoverageImportError::NoMatchingSources),
                Some("unavailable.info") => Err(CoverageImportError::Unavailable),
                _ => Err(CoverageImportError::InvalidReport("unknown".into())),
            }
        }
    }

    #[component]
    fn ImportHarness() -> impl IntoElement {
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        plugins::initialize();
        crate::plugins::bind_shortcuts();
        store::seed_plugin_editor();
        store::state().update(|s| {
            s.project.root = "workspace".into();
            for file in &mut s.files {
                file.full_path = s.project.root.join(file.path.as_str());
            }
            s.files[0].content = Some("first\nsecond".into());
        });
        let gutter = coverage_decorations(false);
        view()
            .size_full()
            .flex_col()
            .child(text(move || format!("Marks {}", gutter.get().len())))
            .child(text(|| {
                store::state()
                    .with(|s| format!("Cursor {:?} {:?}", s.active_file_index, s.pending_jump))
            }))
            .child(results::report_panel())
            .child(crate::plugins::plugin_window())
    }

    #[test]
    fn imports_ci_coverage_from_empty_and_toolbar_and_recovers_from_cancel_and_errors()
    -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        let run = Arc::new(AtomicUsize::new(0));
        let discover = Arc::new(AtomicUsize::new(0));
        let imports = Arc::new(AtomicUsize::new(0));
        set_app_services(AppServices {
            tests: Arc::new(Importer {
                run: run.clone(),
                discover: discover.clone(),
                imports: imports.clone(),
            }),
            ..original
        });
        let mut ui = Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(980.), px(580.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ImportHarness>())
        })
        .expect("coverage import");
        ui.wait_for("No coverage report")?;
        ui.wait_for("Import a report collected in CI from disk")?;
        ui.on_pick_paths(vec![Path::new("/ci/good.info").to_path_buf()])?;
        ui.press("Import a report collected in CI from disk")?;
        ui.wait_for("66.7%  2/3")?;
        ui.wait_for("Marks 2")?;
        ui.wait_for("Imported 2 coverage file(s).")?;
        assert_eq!(imports.load(Ordering::Relaxed), 1);
        assert_eq!(run.load(Ordering::Relaxed), 0);
        assert_eq!(discover.load(Ordering::Relaxed), 0);

        ui.press("inactive.rs")?;
        ui.wait_for("Cursor Some(1) Some((0, 0))")?;
        ui.wait_for("Marks 1")?;

        // Cancelling the picker keeps the current report and shows no error.
        ui.on_pick_paths(Vec::new())?;
        ui.press("Import Coverage Report")?;
        ui.wait(Duration::from_millis(120))?;
        assert_eq!(imports.load(Ordering::Relaxed), 1);
        assert_eq!(ui.screen().count("text:active.ets")?, 1);
        assert!(!ui.screen().matches("import failed")?);

        // Invalid files show an error but never replace the valid report.
        ui.on_pick_paths(vec![Path::new("/ci/bad.info").to_path_buf()])?;
        ui.press("Import Coverage Report")?;
        ui.wait_for("Unsupported coverage report format. Select LCOV, Istanbul JSON, coverageReport.json or Cobertura XML.")?;
        assert_eq!(imports.load(Ordering::Relaxed), 2);
        assert_eq!(ui.screen().count("text:active.ets")?, 1);
        ui.wait_for("66.7%  2/3")?;

        // Any error variant leaves the existing report in place.
        for (name, expected) in [
            (
                "empty.info",
                "The coverage report contains no coverage records.",
            ),
            (
                "invalid.info",
                "The coverage report is invalid or corrupted.",
            ),
            (
                "unreadable.info",
                "Cannot read the selected coverage report.",
            ),
            (
                "unmapped.info",
                "No files in the coverage report match sources in this project.",
            ),
            ("unavailable.info", "Coverage import is not available."),
        ] {
            ui.on_pick_paths(vec![Path::new("/ci").join(name)])?;
            ui.press("Import Coverage Report")?;
            ui.wait_for(expected)?;
            ui.wait_for("66.7%  2/3")?;
        }

        // Keyboard entry from the command palette imports and clears the error.
        ui.press_key("mod+shift+p")?;
        ui.wait_for("id:workbench.query")?;
        ui.type_text("id:workbench.query", "coverage.import")?;
        ui.wait_for("id:workbench.result-0")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        ui.wait_for("66.7%  2/3")?;
        ui.press_key("mod+shift+p")?;
        ui.wait_for("id:workbench.query")?;
        ui.type_text("id:workbench.query", "coverage.import")?;
        ui.wait_for("id:workbench.result-0")?;
        ui.on_pick_paths(vec![Path::new("/ci/good2.info").to_path_buf()])?;
        ui.press_key("enter")?;
        ui.wait_for("100.0%  3/3")?;
        ui.wait_for("Imported 2 coverage file(s).")?;
        ui.wait_for_gone("Coverage import is not available.", Duration::from_secs(1))?;

        // Partial path mapping reports unmapped paths and uses the mapped files.
        ui.on_pick_paths(vec![Path::new("/ci/partial.json").to_path_buf()])?;
        ui.press("Import Coverage Report")?;
        ui.wait_for(
            "Imported 2 coverage file(s). 1 report path(s) were not found in this project.",
        )?;
        ui.wait_for("100.0%  3/3")?;
        assert_eq!(run.load(Ordering::Relaxed), 0);
        assert_eq!(discover.load(Ordering::Relaxed), 0);
        Ok(())
    }

    #[test]
    fn partial_branches_take_precedence_and_out_of_range_marks_are_dropped() {
        let ToolReport::Coverage { files } = sample(0) else {
            unreachable!()
        };
        let bars = marks(&files[0], 2);
        assert_eq!(bars.len(), 2);
        assert_eq!(
            bars[0].gutter.as_ref().unwrap().class.as_deref(),
            Some("bg-amber-400")
        );
        assert_eq!(
            bars[1].gutter.as_ref().unwrap().class.as_deref(),
            Some("bg-red-500")
        );
        assert_eq!(marks(&files[0], 1).len(), 1);
    }
}
