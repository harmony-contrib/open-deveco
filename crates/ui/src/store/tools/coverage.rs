//! A report belongs to its producing workspace and authorization generation.
//! A stale run keeps its rerun button but cannot navigate or paint the editor.
use super::{results, run_coverage, tool_running};
use crate::{
    controls::{button, secondary_button, secondary_icon_button},
    i18n::tr,
    icons::Lucide,
    store,
};
use nsh_base::{
    editor::{EditorDecoration, EditorGutterMark, EditorPosition, EditorRange},
    theme,
};
use nsh_core::prelude::*;
use open_deveco_core::plugin::{
    CoverageCount, CoverageFile, CoverageSummary, ToolAction, ToolReport,
};
use std::collections::BTreeMap;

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

pub(super) fn begin() {
    results::clear_coverage();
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

pub(crate) fn coverage_decorations(split: bool) -> Memo<Vec<EditorDecoration>> {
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

const PAGE: usize = 40;
pub(super) fn panel(action: &ToolAction, files: &[CoverageFile]) -> AnyElement {
    let rerun = action.clone();
    let heading = crate::panels::panel_toolbar()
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
        .child(
            secondary_icon_button(Lucide::RefreshCw, tr("plugin_tools.rerun"), move || {
                run_coverage(rerun.clone())
            })
            .disabled(tool_running),
        )
        .child(crate::panels::hide_tool());
    let mut body = view()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .child(heading);
    let tracking = crate::projects::local::<Tracking>();
    // Hiding gutter decorations must not remount the report and its controls.
    let stale = computed(move || tracking.with(|s| s.stale));
    if stale.get() {
        return body
            .child(text(tr("coverage.stale")).p_3().text_size(px(12.)))
            .into_element();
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
        AppServices,
        plugin::{TestRequest, ToolRequest, ToolResult, ToolService},
    };
    use serde_json::json;
    use std::{
        path::Path,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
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
