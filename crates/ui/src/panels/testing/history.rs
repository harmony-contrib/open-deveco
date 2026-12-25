//! Read-only review shares the details pane; it never replaces results,
//! selections or coverage used by the live tree and run commands.
use super::{
    Selection, console, icon_button, lucide_icon, row, status_color, status_key, testing, tree,
};
use crate::{
    controls::button as action,
    editor::CodeViewTypography,
    i18n::tr,
    icons::Lucide,
    store::testing::history::{History, PAGE, Pair, Review, Run, Side, assertion},
};
use nsh_base::{DiffLayout, diff_view, theme};
use nsh_core::prelude::*;
use open_deveco_core::{TestKind, TestResult};

fn edit(f: impl FnOnce(&mut History)) {
    tree().update(|s| f(&mut s.history))
}

pub(super) fn button() -> impl IntoElement {
    icon_button(
        Lucide::Clock,
        tr("testing.history_title"),
        || tree().with(|s| s.history.is_open()),
        || edit(History::toggle),
    )
    .test_id("hypium.history")
    .disabled(|| tree().with(|s| s.history.runs.is_empty()))
}

fn column() -> View {
    view().flex_col().min_w(px(0.)).w_full().gap_1()
}

fn operand(key: &'static str, value: &str, id: &str, role: &'static str) -> View {
    let copy = value.to_owned();
    view()
        .flex_col()
        .flex_1()
        .min_w(px(144.))
        .max_w(relative(1.))
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().border)
        .child(
            row()
                .px_2()
                .bg(move || crate::theme::role(role).opacity(0.11))
                .child(
                    text(tr(key))
                        .flex_1()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    icon_button(
                        Lucide::Copy,
                        tr("menu.copy"),
                        || false,
                        move || console::copy(copy.clone()),
                    )
                    .test_id(&format!("{id}.copy")),
                ),
        )
        .child(
            text(value.to_owned())
                .px_2()
                .py_1()
                .text_size(px(12.))
                .font_family("monospace")
                .test_id(id),
        )
}

pub(super) fn comparison(r: &TestResult) -> Option<View> {
    assertion_view(r, "hypium.assertion")
}

fn assertion_view(r: &TestResult, id: &str) -> Option<View> {
    let (expected, actual) = assertion(r)?;
    // A resort rebuilds the visible rows. Keep the comparison attached to the
    // selected result and history run, independently of its current position.
    let identity = (id.to_owned(), r.id.clone());
    let toggle = identity.clone();
    let open = computed(move || tree().with(|t| t.expanded_assertion.as_ref() == Some(&identity)));
    let old = SharedString::from(expected.to_owned());
    let new = SharedString::from(actual.to_owned());
    let diff_id = format!("{id}.diff");
    Some(
        column()
            .test_id(id)
            .child(
                row()
                    .w_full()
                    .child(
                        text(tr("testing.history_assertion"))
                            .flex_1()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        icon_button(
                            Lucide::GitCompare,
                            tr("testing.history_diff"),
                            move || open.get(),
                            move || {
                                tree().update(|t| {
                                    t.expanded_assertion = (t.expanded_assertion.as_ref()
                                        != Some(&toggle))
                                    .then(|| toggle.clone());
                                })
                            },
                        )
                        .test_id(&format!("{id}.toggle")),
                    ),
            )
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .w_full()
                    .gap_1()
                    .min_w(px(0.))
                    .child(operand(
                        "testing.history_expected",
                        expected,
                        &format!("{id}.expected"),
                        "diff-removed",
                    ))
                    .child(operand(
                        "testing.history_actual",
                        actual,
                        &format!("{id}.actual"),
                        "diff-added",
                    )),
            )
            .child(when(
                move || open.get(),
                move || {
                    diff_view()
                        .classes(crate::theme::diff_classes())
                        .test_id(&diff_id)
                        .layout(DiffLayout::Unified)
                        .soft_wrap(true)
                        .inline(nsh_base::DiffInline::Word)
                        .fixed_code_typography(13., 20.)
                        .line_numbers(false)
                        .w_full()
                        .min_w(px(0.))
                        .h(px(140.))
                        .old_value(Some(old.clone()))
                        .new_value(Some(new.clone()))
                },
            )),
    )
}

fn title(run: &Run) -> String {
    format!("#{} · {}", run.serial, run.time)
}

fn selector(side: Side, run: &Run, expanded: bool) -> View {
    let (key, id) = match side {
        Side::Current => ("testing.history_current", "hypium.history.current"),
        Side::Baseline => ("testing.history_baseline", "hypium.history.baseline"),
    };
    let mut panel = column().child(
        action()
            .flex_row()
            .items_center()
            .gap_1()
            .w_full()
            .min_w(px(0.))
            .min_h(px(26.))
            .rounded(px(4.))
            .px_1()
            .test_id(id)
            .style_when(expanded, |s| s.bg(|| theme().accent))
            .hover(|s| s.bg(|| theme().secondary))
            .on_press(move || edit(|h| h.choose(side)))
            .child(
                text(tr(key))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                text(title(run))
                    .text_size(px(12.))
                    .min_w(px(0.))
                    .flex_1()
                    .truncate(),
            )
            .child(lucide_icon(
                if expanded {
                    Lucide::ChevronRight
                } else {
                    Lucide::ChevronDown
                },
                14.,
                || color(theme().muted_foreground),
            )),
    );
    let mut counts = row().flex_wrap().gap_2().px_1();
    for (status, n) in [
        open_deveco_core::TestStatus::Passed,
        open_deveco_core::TestStatus::Failed,
        open_deveco_core::TestStatus::Skipped,
    ]
    .into_iter()
    .zip(run.counts)
    {
        counts = counts.child(
            text(format!("{} {n}", nsh_core::t!(status_key(status))))
                .text_size(px(11.))
                .text_color(move || status_color(status)),
        );
    }
    if run.cancelled {
        counts = counts.child(text(tr("testing.cancelled")).text_size(px(11.)));
    }
    panel = panel.child(counts);
    if !run.errors.is_empty() {
        panel = panel.child(
            text(run.errors.clone())
                .text_size(px(12.))
                .text_color(|| theme().destructive),
        );
    }
    if run.truncated {
        panel = panel.child(
            text(tr("testing.history_truncated"))
                .text_size(px(11.))
                .text_color(crate::theme::warning),
        );
    }
    panel
}

fn choices(history: &History, current: usize) -> View {
    let mut items = column().bg(|| theme().secondary).p_1().rounded(px(4.));
    for (i, run) in history.runs.iter().enumerate() {
        items = items.child(
            action()
                .test_id(&format!("hypium.history.choice.{i}"))
                .w_full()
                .min_w(px(0.))
                .px_1()
                .h(px(26.))
                .flex_row()
                .items_center()
                .gap_1()
                .style_when(i == current, |v| v.bg(|| theme().accent))
                .selected(move || i == current)
                .hover(|v| v.bg(|| theme().sidebar_accent))
                .on_press(move || edit(|h| h.select(i)))
                .child(text(title(run)).text_size(px(12.)).truncate().flex_1())
                .child(
                    text(format!(
                        "{} / {}",
                        run.counts[0],
                        run.counts.iter().sum::<usize>()
                    ))
                    .text_size(px(11.)),
                ),
        );
    }
    items
}

fn metric(case: Option<&TestResult>, truncated: bool) -> AnyElement {
    let Some(case) = case else {
        return text(tr(if truncated {
            "testing.history_unavailable"
        } else {
            "testing.history_absent"
        }))
        .text_size(px(11.))
        .text_color(|| theme().muted_foreground)
        .into_element();
    };
    let status = case.status;
    let mut label = nsh_core::t!(status_key(status));
    if let Some(ms) = case.duration_ms {
        label.push_str(&format!(" {ms} ms"));
    }
    text(label)
        .text_size(px(11.))
        .text_color(move || status_color(status))
        .into_element()
}

fn detail(run: &Run, case: &TestResult) -> View {
    let mut body = column()
        .pl_2()
        .py_1()
        .border_l_1()
        .border_color(|| theme().border)
        .child(
            row()
                .flex_wrap()
                .child(
                    text(title(run))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(metric(Some(case), false)),
        );
    if !case.message.is_empty() {
        body = body.child(
            text(case.message.clone())
                .font_family("monospace")
                .text_size(px(12.)),
        );
    }
    if let Some(diff) = assertion_view(case, &format!("hypium.history.assertion.{}", run.serial)) {
        body = body.child(diff);
    }
    body
}

fn entry(
    index: usize,
    pair: Pair<'_>,
    selected: bool,
    current: &Run,
    baseline: Option<&Run>,
) -> View {
    let file_suffix = (!pair.id.file.as_os_str().is_empty())
        .then(|| {
            pair.id
                .file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| pair.id.file.display().to_string())
        })
        .map_or_else(String::new, |file| format!(" ({file})"));
    let context = format!(
        "{} · {} › {}{}",
        pair.id.module,
        nsh_core::t!(if pair.id.kind == TestKind::LocalTest {
            "testing.local"
        } else {
            "testing.instrument"
        }),
        pair.id.suite,
        file_suffix
    );
    let mut title = pair
        .id
        .case
        .as_ref()
        .map_or_else(|| context.clone(), |name| format!("{name} · {context}"));
    if pair.ordinal > 1 {
        title.push_str(&format!(" #{}", pair.ordinal));
    }
    let mut metrics = row().w_full().flex_wrap().pl_4();
    if let Some(run) = baseline {
        metrics = metrics
            .child(metric(pair.before, run.truncated))
            .child(text("→").text_size(px(12.)));
    }
    metrics = metrics.child(metric(pair.after, current.truncated));
    if let Some(before) = pair.before.and_then(|r| r.duration_ms)
        && let Some(after) = pair.after.and_then(|r| r.duration_ms)
    {
        let delta = i128::from(after) - i128::from(before);
        metrics = metrics.child(
            text(format!("({delta:+} ms)"))
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        );
    }
    let label = text(title).text_size(px(12.)).flex_1().min_w(px(0.));
    let mut item = column().child(
        action()
            .w_full()
            .flex_col()
            .min_w(px(0.))
            .py_1()
            .px_1()
            .test_id(&format!("hypium.history.case.{index}"))
            .selected(move || selected)
            .style_when(selected, |v| v.bg(|| theme().accent))
            .hover(|s| s.bg(|| theme().secondary))
            .on_press(move || edit(|h| h.inspect(index)))
            .child(
                row()
                    .w_full()
                    .child(lucide_icon(
                        if selected {
                            Lucide::ChevronDown
                        } else {
                            Lucide::ChevronRight
                        },
                        12.,
                        || color(theme().muted_foreground),
                    ))
                    .child(if selected { label } else { label.truncate() }),
            )
            .child(metrics),
    );
    if selected {
        if let (Some(run), Some(case)) = (baseline, pair.before) {
            item = item.child(detail(run, case));
        }
        if let Some(case) = pair.after {
            item = item.child(detail(current, case));
        }
    }
    item
}

fn pagination(r: Review, total: usize) -> View {
    let page = r.page;
    let count = total.div_ceil(PAGE);
    row()
        .w_full()
        .justify_between()
        .child(
            icon_button(
                Lucide::ChevronLeft,
                tr("testing.history_prev"),
                || false,
                move || edit(|h| h.page(page.saturating_sub(1))),
            )
            .disabled(move || page == 0)
            .test_id("hypium.history.prev"),
        )
        .child(text(format!("{} / {count}", page + 1)).text_size(px(12.)))
        .child(
            icon_button(
                Lucide::ChevronRight,
                tr("testing.history_next"),
                || false,
                move || edit(|h| h.page(page + 1)),
            )
            .disabled(move || page + 1 >= count)
            .test_id("hypium.history.next"),
        )
}

pub(super) fn review(t: &testing::Tree) -> Option<View> {
    let history = &t.history;
    let r = history.review()?;
    let current = history.runs.get(r.current)?;
    let baseline = r
        .baseline
        .and_then(|i| history.runs.get(i).map(AsRef::as_ref));
    let single = history.runs.len() == 1;
    let selection = Selection::new();
    let mut panel = selection
        .area(column().p_2().test_id("hypium.history.review"))
        .child(
            row()
                .w_full()
                .child(
                    icon_button(
                        Lucide::ArrowLeft,
                        tr("testing.history_back"),
                        || false,
                        || edit(History::close),
                    )
                    .test_id("hypium.history.back"),
                )
                .child(
                    text(tr("testing.history_title"))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .flex_1()
                        .min_w(px(0.)),
                )
                .child(
                    icon_button(
                        Lucide::GitCompare,
                        tr("testing.history_compare"),
                        move || r.baseline.is_some(),
                        || edit(History::compare),
                    )
                    .disabled(move || single)
                    .test_id("hypium.history.compare"),
                )
                .child(
                    icon_button(
                        Lucide::ListFilter,
                        tr("testing.history_changed"),
                        move || r.changes,
                        || edit(History::filter),
                    )
                    .disabled(move || r.baseline.is_none())
                    .test_id("hypium.history.filter"),
                ),
        );
    if let Some(before) = baseline {
        panel = panel.child(selector(
            Side::Baseline,
            before,
            r.chooser == Some(Side::Baseline),
        ));
        if r.chooser == Some(Side::Baseline) {
            panel = panel.child(choices(history, r.baseline?));
        }
    }
    panel = panel.child(selector(
        Side::Current,
        current,
        r.chooser == Some(Side::Current),
    ));
    if r.chooser == Some(Side::Current) {
        panel = panel.child(choices(history, r.current));
    }
    let rows = r.rows(history);
    if rows.is_empty() {
        let key = if r.changes {
            "testing.history_same"
        } else {
            "testing.history_empty"
        };
        panel = panel.child(
            text(tr(key))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    }
    if rows.len() > PAGE {
        panel = panel.child(pagination(r, rows.len()));
    }
    for (index, pair) in rows.into_iter().enumerate().skip(r.page * PAGE).take(PAGE) {
        panel = panel.child(entry(
            index,
            pair,
            r.selected == Some(index),
            current,
            baseline,
        ));
    }
    Some(panel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{LanguageOption, init_i18n};
    use nsh_testing::Headless;
    use open_deveco_core::{TestId, TestRunReport, TestStatus};

    fn result(failed: bool, ms: u64) -> TestResult {
        TestResult {
            id: TestId {
                module: "entry".into(),
                kind: TestKind::LocalTest,
                suite: "Math".into(),
                case: Some("adds".into()),
                ..Default::default()
            },
            status: if failed {
                TestStatus::Failed
            } else {
                TestStatus::Passed
            },
            message: if failed {
                "expect 5 equals 4".into()
            } else {
                "success".into()
            },
            location: None,
            duration_ms: Some(ms),
        }
    }

    #[component]
    fn HistoryHarness() -> impl IntoElement {
        init_i18n(LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        tree().set(testing::Tree::default());
        view()
            .size_full()
            .flex_col()
            .child(
                row()
                    .child(button())
                    .child(
                        action()
                            .test_id("sort")
                            .on_press(|| tree().update(|s| s.by_duration = !s.by_duration))
                            .child(text("Sort")),
                    )
                    .child(
                        action()
                            .test_id("seed")
                            .on_press(|| {
                                edit(|h| {
                                    for case in
                                        [result(false, 10), result(true, 40), result(false, 20)]
                                    {
                                        h.push(&TestRunReport {
                                            results: vec![case],
                                            ..Default::default()
                                        });
                                    }
                                })
                            })
                            .child(text("Seed")),
                    ),
            )
            .child(scroll().flex_1().min_h(px(0.)).child(dynamic(|| {
                tree().with(|s| review(s).unwrap_or_else(|| comparison(&result(true, 10)).unwrap()))
            })))
    }

    #[test]
    fn narrow_history_compares_runs_and_restores_the_live_assertion() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<HistoryHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = nsh_engine::Size::new(px(236.), px(720.));
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("id:hypium.assertion.actual.copy")?;
        assert!(!ui.screen().enabled("id:hypium.history")?);
        for (key, value) in [("expected", "4"), ("actual", "5")] {
            let copy = format!("id:hypium.assertion.{key}.copy");
            assert!(!ui.screen().layout(&copy)?.unwrap().clipped);
            ui.press(&copy)?;
            assert_eq!(ui.screen().clipboard(), Some(value));
        }
        ui.press("id:hypium.assertion.toggle")?;
        ui.wait_for("id:hypium.assertion.diff")?;
        ui.press("id:sort")?;
        ui.wait_for("id:hypium.assertion.diff")?;
        ui.press("id:hypium.assertion.toggle")?;
        ui.press("id:seed")?;
        ui.press("id:hypium.history")?;
        ui.press("id:hypium.history.compare")?;
        ui.wait_for("(-20 ms)")?;
        ui.press("id:hypium.history.case.0")?;
        ui.wait_for("id:hypium.history.assertion.2")?;
        ui.press("id:hypium.history.baseline")?;
        ui.press("id:hypium.history.choice.2")?;
        ui.wait_for("(+10 ms)")?;
        ui.press("id:hypium.history.filter")?;
        ui.wait_for("No status changes")?;
        ui.press("id:hypium.history.current")?;
        ui.press("id:hypium.history.choice.1")?;
        ui.wait_for("(+30 ms)")?;
        ui.press("id:hypium.history.back")?;
        ui.wait_for("id:hypium.assertion.toggle")?;
        assert!(!ui.screen().selected("id:hypium.history")?);
        Ok(())
    }
}
