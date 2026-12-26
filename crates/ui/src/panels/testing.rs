//! Hypium tool window and editor CodeLens actions.
mod history;
mod tools;
use super::console::{self, selection::Selection};
use crate::{
    controls::{
        button, hint_tooltip, hint_tooltip_dynamic_key, icon_button, lucide_icon,
        text_field_with_ref,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    store::{
        self,
        testing::{self, tree},
    },
};
use nsh_base::{editor::EditorBlock, h_resizable, resizable_panel, theme};
use nsh_core::{LineHeight, prelude::*};
use open_deveco_core::{
    TestId, TestKind, TestStatus, TestSuite,
    plugin::{CoverageCount, CoverageSummary},
};
use std::{collections::BTreeSet, path::PathBuf};

fn row() -> View {
    view().flex_row().items_center().min_w(px(0.)).gap_1()
}
fn pane() -> View {
    view()
        .flex_col()
        .size_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .text_color(|| theme().foreground)
}
fn disabled() -> bool {
    !testing::can_run()
}
fn actions(id: TestId, skipped: bool, suffix: &str, ambiguous: bool) -> View {
    let disabled = move || skipped || !testing::can_run();
    let (run_id, cover_id) = match id.case.as_deref() {
        Some(case) => (
            format!("hypium.run.case.{}.{}.{case}{suffix}", id.module, id.suite),
            format!(
                "hypium.cover.case.{}.{}.{case}{suffix}",
                id.module, id.suite
            ),
        ),
        None => (
            format!("hypium.run.suite.{}.{}{suffix}", id.module, id.suite),
            format!("hypium.cover.suite.{}.{}{suffix}", id.module, id.suite),
        ),
    };
    let cover_key = if id.kind == TestKind::OhosInstrumentTest {
        "testing.instrument_coverage"
    } else {
        "testing.with_coverage"
    };
    let mut actions = row();
    {
        let coverage_id = id.clone();
        actions = actions.child(
            icon_button(
                Lucide::ChartNoAxesColumn,
                tr(cover_key),
                || false,
                move || testing::cover(coverage_id.clone()),
            )
            .disabled(disabled)
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .test_id(&cover_id),
        );
        let target = id.clone();
        actions = actions.child(
            icon_button(
                Lucide::Bug,
                tr("plugin_tools.debug_case"),
                || false,
                move || testing::debug(target.clone()),
            )
            .disabled(disabled),
        );
    }
    let tooltip: SharedString = if ambiguous {
        format!(
            "{} · {}",
            nsh_core::t!("plugin_tools.run_case"),
            nsh_core::t!("testing.ambiguous_badge")
        )
        .into()
    } else {
        nsh_core::t!("plugin_tools.run_case").into()
    };
    actions.child(
        icon_button(
            Lucide::Play,
            tooltip,
            || false,
            move || testing::run(id.clone()),
        )
        .disabled(disabled)
        .test_id(&run_id),
    )
}
fn status_key(status: TestStatus) -> &'static str {
    match status {
        TestStatus::Running => "testing.running",
        TestStatus::Failed => "testing.failed",
        TestStatus::Passed => "plugin_tools.passed",
        TestStatus::Skipped => "plugin_tools.skipped",
    }
}
fn status_color(status: TestStatus) -> AdaptiveColor {
    match status {
        TestStatus::Passed => crate::theme::success(),
        TestStatus::Failed => theme().destructive,
        TestStatus::Running => crate::theme::link(),
        TestStatus::Skipped => theme().muted_foreground,
    }
}

fn toolbar(query: Signal<String>, failures: Signal<bool>) -> View {
    let search_ref = element_ref();
    let search_focused = signal(false);
    search_ref.on_focus_in(move || search_focused.set(true));
    search_ref.on_focus_out(move || search_focused.set(false));
    effect(move || {
        if search_focused.get() && !query.with(String::is_empty) {
            nsh_core::element::on_key_with(
                "escape",
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    ..Default::default()
                },
                move |_| query.set(String::new()),
            );
        }
    });
    super::panel_toolbar()
        .child(
            row()
                .max_w(relative(1.))
                .flex_wrap()
                .child(super::panel_title(store::BottomTab::Tests))
                .child(
                    icon_button(
                        Lucide::Settings2,
                        tr("testing.configure"),
                        || false,
                        crate::windows::test_configuration::open,
                    )
                    .disabled(testing::running)
                    .test_id("hypium.configure"),
                )
                .child(
                    crate::controls::command_button(
                        Lucide::Play,
                        "testing.run_all",
                        || false,
                        testing::run_all,
                    )
                    .disabled(disabled)
                    .test_id("hypium.run"),
                )
                .child(
                    crate::controls::command_button(
                        Lucide::RotateCcw,
                        "testing.rerun",
                        || false,
                        testing::rerun_failed,
                    )
                    .disabled(|| !testing::can_rerun())
                    .test_id("hypium.rerun"),
                )
                .child(
                    icon_button(
                        Lucide::Square,
                        tr("testing.stop"),
                        || false,
                        store::cancel_active_build,
                    )
                    .disabled(|| !testing::running() || store::cancelling())
                    .test_id("hypium.stop"),
                )
                .child(
                    crate::controls::command_button(
                        Lucide::ChartNoAxesColumn,
                        "testing.local_coverage",
                        || false,
                        testing::run_coverage,
                    )
                    .accessibility_label(|| {
                        SharedString::from(nsh_core::t!(testing::local_coverage_tooltip_key()))
                    })
                    .tooltip(hint_tooltip_dynamic_key(
                        testing::local_coverage_tooltip_key,
                    ))
                    .disabled(|| !testing::can_cover())
                    .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                    .test_id("hypium.cover"),
                )
                .child(
                    icon_button(
                        Lucide::FileCode,
                        tr("testing.export_xml"),
                        || false,
                        || testing::export(open_deveco_core::TestReportFormat::JunitXml),
                    )
                    .disabled(|| !testing::can_export())
                    .test_id("hypium.export.xml"),
                )
                .child(
                    icon_button(
                        Lucide::FileText,
                        tr("testing.export_html"),
                        || false,
                        || testing::export(open_deveco_core::TestReportFormat::Html),
                    )
                    .disabled(|| !testing::can_export())
                    .test_id("hypium.export.html"),
                )
                .child(
                    icon_button(
                        Lucide::RefreshCw,
                        tr("testing.refresh"),
                        || false,
                        testing::refresh,
                    )
                    .disabled(testing::running)
                    .test_id("hypium.refresh"),
                )
                .child(
                    icon_button(
                        Lucide::Funnel,
                        tr("testing.failures"),
                        move || failures.get(),
                        move || failures.update(|v| *v = !*v),
                    )
                    .test_id("hypium.filter"),
                )
                .child(history::button())
                .child(
                    icon_button(
                        Lucide::ArrowDownAZ,
                        tr("testing.duration"),
                        || tree().with(|t| t.by_duration),
                        || tree().update(|t| t.by_duration = !t.by_duration),
                    )
                    .test_id("hypium.duration"),
                )
                .child(
                    icon_button(
                        Lucide::RotateCw,
                        tr("testing.auto"),
                        || tree().with(|t| t.auto_test),
                        testing::toggle_auto,
                    )
                    .test_id("hypium.auto"),
                )
                .child(tools::recording())
                .child(
                    text_field_with_ref(search_ref)
                        .w(px(148.))
                        .placeholder(tr_string("testing.search"))
                        .value(move || query.get())
                        .on_change(move |s: &str| query.set(s.into()))
                        .test_id("hypium.search"),
                ),
        )
        .child(
            row()
                .flex_wrap()
                .child(dynamic(|| {
                    tree().with(|s| {
                        let counts_for = |map: &std::collections::BTreeMap<
                            TestId,
                            open_deveco_core::TestResult,
                        >| {
                            let mut counts = row().flex_wrap().gap_2();
                            for status in
                                [TestStatus::Passed, TestStatus::Failed, TestStatus::Skipped]
                            {
                                let n = map.values().filter(|r| r.status == status).count();
                                counts = counts.child(
                                    text(SharedString::from(format!(
                                        "{} {n}",
                                        nsh_core::t!(status_key(status))
                                    )))
                                    .text_size(px(12.))
                                    .text_color(move || status_color(status)),
                                );
                            }
                            counts
                        };
                        if !s.has_retained_results() {
                            counts_for(&s.results).test_id("hypium.summary.current")
                        } else {
                            row()
                                .flex_wrap()
                                .gap_3()
                                .child(
                                    row()
                                        .flex_wrap()
                                        .gap_1p5()
                                        .test_id("hypium.summary.current")
                                        .child(
                                            text(SharedString::from(format!(
                                                "{}:",
                                                nsh_core::t!("testing.current_run")
                                            )))
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(|| theme().foreground),
                                        )
                                        .child(counts_for(&s.run_results)),
                                )
                                .child(
                                    row()
                                        .flex_wrap()
                                        .gap_1p5()
                                        .tooltip(hint_tooltip(tr("testing.retained_hint")))
                                        .test_id("hypium.summary.retained")
                                        .child(
                                            text(SharedString::from(format!(
                                                "{}:",
                                                nsh_core::t!("testing.retained_total")
                                            )))
                                            .text_size(px(11.5))
                                            .text_color(|| theme().muted_foreground),
                                        )
                                        .child(counts_for(&s.results)),
                                )
                        }
                    })
                }))
                .child(super::hide_tool()),
        )
}

fn source(path: PathBuf, line: u32, column: u32) {
    store::open_diagnostic_location(store::current_project_root().join(path), line, column);
}

fn tree_view(query: Signal<String>, failures: Signal<bool>) -> impl IntoElement {
    let folded = signal(BTreeSet::<TestId>::new());
    pane().child(scroll().flex_1().min_h(px(0.)).child(dynamic(move || {
        let filter = query.get().to_lowercase();
        let failed = failures.get();
        tree().with(|t| {
            let mut list = view().flex_col().w_full().p_1();
            let mut shown = 0;
            let mut last = None;
            let mut suite_totals =
                std::collections::BTreeMap::<(&str, TestKind, String), usize>::new();
            for suite in &t.suites {
                *suite_totals
                    .entry((&suite.module, suite.kind, suite.qualified_name()))
                    .or_default() += 1;
            }
            let mut suite_occurrences =
                std::collections::BTreeMap::<(&str, TestKind, String), usize>::new();
            for (suite_index, suite) in t.suites.iter().enumerate() {
                let parent = suite.id(None);
                let suite_key = (suite.module.as_str(), suite.kind, parent.suite.clone());
                let duplicate_suites = suite_totals.get(&suite_key).copied().unwrap_or(1) > 1;
                let suite_occ = *suite_occurrences
                    .entry(suite_key)
                    .and_modify(|n| *n += 1)
                    .or_insert(0);
                if folded.with(|rows| {
                    (1..=suite.parents.len()).any(|n| {
                        let prefix = suite.parents[..n].join(".");
                        t.suites[..suite_index]
                            .iter()
                            .rposition(|s| {
                                s.module == suite.module
                                    && s.kind == suite.kind
                                    && s.file == suite.file
                                    && s.qualified_name() == prefix
                            })
                            .is_some_and(|idx| rows.contains(&t.suites[idx].id(None)))
                    })
                }) {
                    continue;
                }
                let matched = parent.suite.to_lowercase().contains(&filter)
                    || suite.module.to_lowercase().contains(&filter);
                let cases = tools::cases(suite, t, matched, &filter, failed);
                if cases.is_empty() && (!matched || failed || !suite.cases.is_empty()) {
                    continue;
                }
                shown += 1;
                let group = (&suite.module, suite.kind);
                if last != Some(group) {
                    last = Some(group);
                    let key = if suite.kind == TestKind::LocalTest {
                        "testing.local"
                    } else {
                        "testing.instrument"
                    };
                    let module = suite.module.clone();
                    let kind = suite.kind;
                    list = list.child(
                        row()
                            .h(px(26.))
                            .pl_2()
                            .w_full()
                            .child(
                                text(SharedString::from(format!(
                                    "{} · {}",
                                    suite.module,
                                    nsh_core::t!(key)
                                )))
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex_1()
                                .truncate()
                                .text_color(|| theme().muted_foreground),
                            )
                            .child({
                                let group_id = format!(
                                    "hypium.run.group.{}.{}",
                                    module,
                                    if kind == TestKind::LocalTest {
                                        "local"
                                    } else {
                                        "instrument"
                                    }
                                );
                                icon_button(
                                    Lucide::Play,
                                    tr("testing.run_group"),
                                    || false,
                                    move || testing::run_group(module.clone(), kind),
                                )
                                .disabled(disabled)
                                .test_id(&group_id)
                            }),
                    );
                }
                let indent = 14. * suite.parents.len().min(8) as f32;
                let id = suite.id(None);
                let toggle = id.clone();
                let collapsed = folded.with(|set| set.contains(&id));
                let file = suite.file.clone();
                let line = suite.line;
                let occ_suffix = if suite_occ > 0 {
                    format!(".{suite_occ}")
                } else {
                    String::new()
                };
                let collapse_id = format!(
                    "hypium.collapse.suite.{}.{}{occ_suffix}",
                    suite.module, parent.suite
                );
                let file_badge = duplicate_suites.then(|| {
                    let short = suite
                        .file
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| suite.file.display().to_string());
                    let label = format!("{short}:{}", suite.line);
                    let full = format!("{}:{}", suite.file.display(), suite.line);
                    text(SharedString::from(label))
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground)
                        .truncate()
                        .tooltip(hint_tooltip(SharedString::from(full)))
                });
                let suite_ambiguous = !TestSuite::filter_conflicts(&t.suites, &id).is_empty();
                let mut suite_btn = button()
                    .test_id(&collapse_id)
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .flex_row()
                    .gap_1()
                    .items_center()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(|| theme().secondary))
                    .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                    .on_press(move || {
                        folded.update(|set| {
                            if !set.remove(&toggle) {
                                set.insert(toggle.clone());
                            }
                        })
                    })
                    .child(lucide_icon(
                        if collapsed {
                            Lucide::ChevronRight
                        } else {
                            Lucide::ChevronDown
                        },
                        14.,
                        || color(theme().muted_foreground),
                    ))
                    .child(
                        text(SharedString::from(suite.name.clone()))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate(),
                    );
                if let Some(badge) = file_badge {
                    suite_btn = suite_btn.child(badge);
                }
                list = list.child(
                    row()
                        .w_full()
                        .pl(px(indent))
                        .h(px(26.))
                        .child(suite_btn)
                        .child(
                            icon_button(
                                Lucide::Crosshair,
                                tr("testing.source"),
                                || false,
                                move || source(file.clone(), line, 1),
                            )
                            .test_id(&format!(
                                "hypium.source.suite.{}.{}{occ_suffix}",
                                suite.module, parent.suite
                            )),
                        )
                        .child(actions(id, suite.skipped, &occ_suffix, suite_ambiguous)),
                );
                if collapsed {
                    continue;
                }
                let mut case_counts = std::collections::BTreeMap::<&str, usize>::new();
                for (case, _) in &cases {
                    *case_counts.entry(case.name.as_str()).or_default() += 1;
                }
                let mut case_occurrences = std::collections::BTreeMap::<&str, usize>::new();
                for (case, id) in cases {
                    let case_occ = *case_occurrences
                        .entry(case.name.as_str())
                        .and_modify(|n| *n += 1)
                        .or_insert(0);
                    let duplicate_case_in_suite =
                        case_counts.get(case.name.as_str()).copied().unwrap_or(1) > 1;
                    let case_suffix = if case_occ > 0 {
                        format!(".{suite_occ}.{case_occ}")
                    } else if suite_occ > 0 {
                        format!(".{suite_occ}")
                    } else {
                        String::new()
                    };
                    let case_btn_id = format!(
                        "hypium.case.{}.{}.{}{case_suffix}",
                        id.module, id.suite, case.name
                    );
                    let reported = id.case.as_deref().unwrap_or(&case.name).to_owned();
                    let action_id = suite.id(Some(case));
                    let case_ambiguous =
                        !TestSuite::filter_conflicts(&t.suites, &action_id).is_empty();
                    let select = id.clone();
                    let result = t.results.get(&id);
                    let retained = t.is_retained_result(&id);
                    let selected = t.selected.as_ref() == Some(&id);
                    let status = result
                        .map(|r| r.status)
                        .or_else(|| case.skipped.then_some(TestStatus::Skipped));
                    let icon = match status {
                        Some(TestStatus::Passed) => Lucide::CircleCheck,
                        Some(TestStatus::Failed) => Lucide::CircleX,
                        Some(TestStatus::Running) => Lucide::LoaderCircle,
                        Some(TestStatus::Skipped) => Lucide::CircleMinus,
                        None => Lucide::Circle,
                    };
                    let mut item = button()
                        .test_id(&case_btn_id)
                        .min_w(px(0.))
                        .h_full()
                        .flex_1()
                        .flex_row()
                        .gap_1p5()
                        .items_center()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .style_when(selected, |v| v.bg(|| theme().accent))
                        .hover(|v| v.bg(|| theme().secondary))
                        .focus_visible(|v| v.outline(px(2.)).outline_color(|| theme().ring))
                        .on_press(move || {
                            tree().update(|t| {
                                t.selected = Some(select.clone());
                                t.history.close();
                                t.show_coverage = false;
                            })
                        });
                    if retained {
                        item = item.tooltip(hint_tooltip(tr("testing.retained_result")));
                    }
                    item = item
                        .child(lucide_icon(icon, 13., move || {
                            color(
                                status
                                    .map(status_color)
                                    .unwrap_or_else(|| theme().muted_foreground),
                            )
                        }))
                        .child(
                            text(SharedString::from(reported))
                                .text_size(px(12.))
                                .truncate()
                                .flex_1(),
                        );
                    if duplicate_case_in_suite {
                        item = item.child(
                            text(SharedString::from(format!(":{}", case.line)))
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                        );
                    }
                    if let Some(ms) = result.and_then(|r| r.duration_ms) {
                        item = item.child(
                            text(SharedString::from(format!("{ms} ms")))
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                        );
                    }
                    list = list.child(
                        row()
                            .pl(px(20. + indent))
                            .h(px(26.))
                            .w_full()
                            .child(item)
                            .child(actions(
                                action_id,
                                case.skipped || suite.skipped,
                                &case_suffix,
                                case_ambiguous,
                            )),
                    );
                }
            }
            if shown == 0 {
                list = list.child(
                    text(tr(if t.scanning {
                        "testing.scanning"
                    } else if t.suites.is_empty() {
                        "testing.empty"
                    } else {
                        "testing.no_match"
                    }))
                    .p_3()
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
                );
            }
            list
        })
    })))
}

fn rate(n: CoverageCount) -> SharedString {
    if n.total == 0 {
        return "—".into();
    }
    format!(
        "{:.1}% ({}/{})",
        100. * n.covered as f64 / n.total as f64,
        n.covered,
        n.total
    )
    .into()
}
fn summary(
    name: SharedString,
    lines: SharedString,
    branches: SharedString,
    functions: SharedString,
) -> View {
    row()
        .h(px(27.))
        .w_full()
        .px_2()
        .child(text(name).flex_1().truncate().text_size(px(12.)))
        .child(text(lines).w(px(99.)).text_size(px(12.)))
        .child(text(branches).w(px(99.)).text_size(px(12.)))
        .child(text(functions).w(px(99.)).text_size(px(12.)))
}

fn details() -> View {
    tree().with(details_for)
}
fn details_for(t: &testing::Tree) -> View {
    let selection = Selection::new();
    let mut view = selection.area(view().w_full().flex_col().p_2().gap_1());
    if let Some(panel) = history::review(t) {
        return panel;
    }
    if t.show_coverage {
        view = view.child(tools::exports());
        let totals = CoverageSummary::of(&t.coverage);
        view = view
            .child(summary(
                nsh_core::t!("coverage.file").into(),
                nsh_core::t!("coverage.lines").into(),
                nsh_core::t!("coverage.branches").into(),
                nsh_core::t!("coverage.functions").into(),
            ))
            .child(
                summary(
                    nsh_core::t!("testing.total").into(),
                    rate(totals.lines),
                    rate(totals.branches),
                    rate(totals.functions),
                )
                .bg(|| theme().secondary),
            );
        for file in &t.coverage {
            let path = PathBuf::from(&file.path);
            let line = file.target_line().unwrap_or(1);
            let counts = file.summary();
            view = view.child(
                button()
                    .w_full()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(|| theme().secondary))
                    .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                    .on_press(move || source(path.clone(), line, 1))
                    .child(summary(
                        file.path.clone().into(),
                        rate(counts.lines),
                        rate(counts.branches),
                        rate(counts.functions),
                    )),
            );
        }
        return view;
    }
    if let Some(id) = &t.selected
        && let Some((suite, matched_case)) = t.resolved_target(id)
    {
        let result = t.results.get(id);
        let line = matched_case.map_or(suite.line, |c| c.line);
        let (path, row, col) = result
            .and_then(|r| r.location.clone())
            .unwrap_or_else(|| (suite.file.clone(), line, 1));
        let link = format!("{}:{row}:{col}", path.display());
        let message = result
            .map(|r| r.message.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| id.case.as_deref().unwrap_or(&id.suite));
        let detail = format!("{link}  {message}");
        view = view
            .test_id("hypium.details")
            .on_context_menu(
                selection.menu("context.copy_message_location", move || detail.clone()),
            )
            .child(
                text(SharedString::from(format!(
                    "{} › {}",
                    id.suite,
                    id.case.as_deref().unwrap_or_default()
                )))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(13.)),
            )
            .child(
                button()
                    .h(px(22.))
                    .px_1()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .rounded(px(3.))
                    .hover(|s| s.bg(|| theme().accent))
                    .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                    .on_press(move || source(path.clone(), row, col))
                    .test_id("hypium.source")
                    .child(lucide_icon(Lucide::FileCode, 12., || {
                        color(crate::theme::link())
                    }))
                    .child(
                        text(SharedString::from(link))
                            .text_color(crate::theme::link)
                            .text_size(px(12.))
                            .underline(),
                    ),
            );
        if let Some(warning) = testing::ambiguity_warning(&t.suites, id) {
            view = view.child(
                self::row()
                    .test_id("hypium.details.ambiguous")
                    .px_2()
                    .py_1()
                    .rounded(px(4.))
                    .bg(|| crate::theme::warning().opacity(0.10))
                    .border_1()
                    .border_color(|| crate::theme::warning().opacity(0.35))
                    .child(lucide_icon(Lucide::TriangleExclamationPoint, 13., || {
                        color(crate::theme::warning())
                    }))
                    .child(
                        text(SharedString::from(warning))
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.5))
                            .line_height(LineHeight::Normal)
                            .text_color(crate::theme::warning),
                    ),
            );
        }
        if let Some(r) = result {
            let status = r.status;
            let retained = t.is_retained_result(id);
            let mut status_row = self::row().items_center().gap_2().child(
                text(tr(status_key(status)))
                    .text_size(px(12.))
                    .text_color(move || status_color(status)),
            );
            if retained {
                status_row = status_row.child(
                    text(tr("testing.retained_result"))
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground)
                        .test_id("hypium.details.retained"),
                );
            }
            view = view.child(status_row);
            if let Some(diff) = history::comparison(r) {
                view = view.child(diff);
            }
            if let Some(e) = t.evidence.iter().find(|e| e.cases.contains(id)) {
                view = view.child(tools::evidence(e));
            }
            if !r.message.is_empty() {
                view = view.child(
                    text(SharedString::from(r.message.clone()))
                        .text_size(px(12.))
                        .line_height(LineHeight::Normal),
                );
            }
        }
        return view;
    }
    view
}

fn console_selected() -> bool {
    tree().with(|t| {
        !t.history.is_open()
            && !t.show_coverage
            && t.selected
                .as_ref()
                .is_none_or(|id| t.resolved_target(id).is_none())
    })
}

fn output() -> impl IntoElement {
    let logs = computed(testing::logs);
    // Only switch views at the empty/nonempty boundary. Appending output must
    // leave the selectable console, its search field and scroll state mounted.
    when(
        move || logs.with(Vec::is_empty),
        || {
            view().p_2().child(
                text(tr("testing.hint"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            )
        },
    )
    .otherwise(move || {
        console::output(logs, console::Controls::new().prefix("hypium")).test_id("hypium.output")
    })
}

pub(crate) fn panel() -> impl IntoElement {
    let query = signal(String::new());
    let failures = signal(false);
    let right = pane()
        .child(
            row()
                .min_h(px(30.))
                .flex_wrap()
                .px_2()
                .child(
                    button()
                        .px_2()
                        .rounded(px(4.))
                        .h(px(24.))
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .cursor_pointer()
                        .tooltip(hint_tooltip(tr("debugger.console")))
                        .hover(|s| s.bg(|| theme().sidebar_accent))
                        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                        .test_id("hypium.console")
                        .selected(console_selected)
                        .style_when(console_selected, |s| s.bg(|| theme().accent))
                        .on_press(|| {
                            tree().update(|t| {
                                t.selected = None;
                                t.history.close();
                                t.show_coverage = false;
                            })
                        })
                        .child(lucide_icon(Lucide::Terminal, 12., || {
                            color(theme().muted_foreground)
                        }))
                        .child(text(tr("debugger.console")).text_size(px(12.))),
                )
                .child(
                    button()
                        .px_2()
                        .rounded(px(4.))
                        .h(px(24.))
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .cursor_pointer()
                        .tooltip(hint_tooltip(tr("testing.coverage")))
                        .hover(|s| s.bg(|| theme().sidebar_accent))
                        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                        .disabled_style(|s| s.opacity(0.4))
                        .style_when(
                            || tree().with(|s| !s.history.is_open() && s.show_coverage),
                            |s| s.bg(|| theme().accent),
                        )
                        .test_id("hypium.coverage")
                        .selected(|| tree().with(|t| !t.history.is_open() && t.show_coverage))
                        .disabled(|| tree().with(|s| s.coverage.is_empty()))
                        .on_press(|| {
                            tree().update(|t| {
                                t.history.close();
                                t.show_coverage = true;
                            })
                        })
                        .child(lucide_icon(Lucide::ChartNoAxesColumn, 12., || {
                            color(theme().muted_foreground)
                        }))
                        .child(text(tr("testing.coverage")).text_size(px(12.))),
                )
                .child(dynamic(|| {
                    if testing::running() {
                        let key = if store::cancelling() {
                            "status.build_cancelling"
                        } else {
                            "testing.running"
                        };
                        return text(tr(key))
                            .text_size(px(12.))
                            .text_color(crate::theme::link)
                            .test_id("hypium.status")
                            .into_element();
                    }
                    if let Some(key) = tree().with(|t| t.current_run_status()) {
                        let color_fn: fn() -> AdaptiveColor = match key {
                            "testing.cancelled" => crate::theme::warning,
                            "testing.failed" => || theme().destructive,
                            _ => crate::theme::success,
                        };
                        return text(tr(key))
                            .text_size(px(12.))
                            .text_color(color_fn)
                            .test_id("hypium.status")
                            .into_element();
                    }
                    view().into_element()
                })),
        )
        .child(
            when(console_selected, output)
                .otherwise(|| scroll().flex_1().min_h(px(0.)).child(dynamic(details))),
        );
    pane()
        .flex_1()
        .on_key_down(move |event: &nsh_core::KeyEvent| {
            if matches!(event.key.as_ref(), "Escape" | "escape") {
                let history_open = tree().with_untracked(|t| t.history.is_open());
                if history_open {
                    tree().update(|t| t.history.close());
                } else if !query.get_untracked().is_empty() {
                    query.set(String::new());
                }
            }
        })
        .child(toolbar(query, failures))
        .child(when(
            || tree().with(|t| !t.error.is_empty()),
            || super::error_banner(|| tree().with(|t| t.error.clone().into())),
        ))
        .child(
            view().w_full().min_h(px(0.)).flex_1().child(
                h_resizable()
                    .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                    .child(
                        resizable_panel()
                            .min_size(px(208.))
                            .child(tree_view(query, failures)),
                    )
                    .child(resizable_panel().min_size(px(236.)).child(right)),
            ),
        )
}

pub(crate) fn lenses(split: impl Into<store::GroupId>) -> Vec<EditorBlock> {
    let split = split.into();
    let index = store::pane_file_index(split);
    let Some(file) = index.and_then(store::plugin_file) else {
        return vec![];
    };
    if !file.path.ends_with(".test.ets") {
        return vec![];
    }
    if file.dirty {
        return store::gutter::markers(split)
            .tests
            .into_iter()
            .enumerate()
            .filter(|(_, marker)| !marker.skipped)
            .map(|(index, marker)| {
                EditorBlock::above(
                    format!("hypium-live:{}:{index}", split.index()),
                    marker.line,
                    px(22.),
                )
            })
            .collect();
    }
    let path = std::path::Path::new(file.path.as_str());
    tree().with(|t| {
        let mut out = vec![];
        for (i, suite) in t
            .suites
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.skipped && s.file == path)
        {
            let id = format!("hypium:{}:{i}", t.generation);
            out.push(EditorBlock::above(
                id.clone(),
                suite.line.saturating_sub(1),
                px(22.),
            ));
            out.extend(
                suite
                    .cases
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| !c.skipped)
                    .map(|(j, c)| {
                        EditorBlock::above(format!("{id}:{j}"), c.line.saturating_sub(1), px(22.))
                    }),
            );
        }
        out
    })
}

fn lens_target(block: &EditorBlock) -> Option<TestId> {
    let mut parts = block.id.strip_prefix("hypium:")?.split(':');
    let generation = parts.next()?.parse::<u64>().ok()?;
    let index = parts.next()?.parse::<usize>().ok()?;
    tree().with(|t| {
        if generation != t.generation {
            return None;
        }
        let suite = t.suites.get(index)?;
        let case = match parts.next() {
            Some(i) => Some(suite.cases.get(i.parse::<usize>().ok()?)?),
            None => None,
        };
        Some(suite.id(case))
    })
}

pub(crate) fn render_lens(block: &EditorBlock) -> AnyElement {
    let (id, name) = if let Some(rest) = block.id.strip_prefix("hypium-live:") {
        let mut parts = rest.split(':');
        let (Some(split), Some(index)) = (
            parts.next().and_then(|value| value.parse::<bool>().ok()),
            parts.next().and_then(|value| value.parse::<usize>().ok()),
        ) else {
            return view().into_element();
        };
        let markers = store::gutter::markers(split);
        let Some(marker) = markers.tests.get(index) else {
            return view().into_element();
        };
        (
            store::testing::gutter_target(&markers.path, marker),
            marker.name.clone(),
        )
    } else {
        let Some(id) = lens_target(block) else {
            return view().into_element();
        };
        let name = id.case.as_ref().unwrap_or(&id.suite).clone();
        (id, name)
    };
    let debug_id = id.clone();
    let cover_id = id.clone();
    let mut lens = row().size_full().pl_2().child(
        button()
            .h(px(21.))
            .px_1()
            .rounded(px(3.))
            .flex_row()
            .gap_1()
            .items_center()
            .hover(|s| s.bg(|| theme().accent))
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .disabled(disabled)
            .on_press(move || testing::run(id.clone()))
            .child(lucide_icon(Lucide::Play, 12., || {
                color(crate::theme::success())
            }))
            .child(
                text(SharedString::from(format!(
                    "{} {name}",
                    nsh_core::t!("plugin_tools.run_case")
                )))
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
            ),
    );
    {
        lens = lens.child(
            button()
                .h(px(21.))
                .px_1()
                .rounded(px(3.))
                .flex_row()
                .items_center()
                .gap_1()
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .disabled(disabled)
                .on_press(move || testing::debug(debug_id.clone()))
                .child(lucide_icon(Lucide::Bug, 12., || {
                    color(crate::theme::success())
                }))
                .child(
                    text(tr("plugin_tools.debug_case"))
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                ),
        );
        lens = lens.child(
            button()
                .h(px(21.))
                .px_1()
                .rounded(px(3.))
                .flex_row()
                .items_center()
                .gap_1()
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .disabled(disabled)
                .on_press(move || testing::cover(cover_id.clone()))
                .child(lucide_icon(Lucide::ChartNoAxesColumn, 12., || {
                    color(crate::theme::success())
                }))
                .child(
                    text(tr("testing.with_coverage"))
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                ),
        );
    }
    lens.into_element()
}
