//! Build History, Overview and Tasks share the Build tool window.
use crate::editor::CodeViewTypography;
use crate::{
    controls::{
        button, icon_button, icon_menu_radio_action, lucide_icon, popup_menu, scope_chip,
        text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store::{self, analysis},
};
use nsh_base::{h_resizable, resizable_panel, theme};
use nsh_core::{
    LineHeight,
    file_dialog::{FileFilter, OpenDialog},
    prelude::*,
};
use open_deveco_core::{
    BuildAnalysis, BuildComparison, BuildInsight, BuildInsightKind, BuildOutcome, BuildPluginShare,
    BuildTaskStatus, BuildTaskTiming, GanttWindow,
};
use std::{collections::BTreeMap, sync::Arc};

fn row() -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_2()
}
fn column() -> View {
    view().w_full().min_w(px(0.)).min_h(px(0.)).flex_col()
}
fn label(s: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(s).text_size(px(12.)).text_color(|| theme().foreground)
}
fn empty() -> View {
    column().flex_1().items_center().justify_center().child(
        text(tr("analysis.empty"))
            .text_size(px(13.))
            .text_color(|| theme().muted_foreground),
    )
}

fn package_tooltip(path: Option<&std::path::Path>) -> SharedString {
    SharedString::from(
        path.and_then(analysis::unsupported_artifact_reason)
            .unwrap_or_else(|| nsh_core::t!("analysis.package")),
    )
}

pub(super) fn actions() -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .child(when(
            || !analysis::opened(),
            || {
                icon_button(
                    Lucide::ChartNoAxesColumn,
                    tr("analysis.build"),
                    || false,
                    analysis::show,
                )
                .test_id("build-analyzer-open")
            },
        ))
        .child(when(
            || analysis::artifact().is_some(),
            || {
                icon_button(
                    Lucide::Package,
                    tr("analysis.package"),
                    || false,
                    || {
                        if let Some(path) = analysis::artifact() {
                            analysis::open_package(path);
                        }
                    },
                )
                .test_id("build-artifact-open")
                .disabled(|| !analysis::artifact_supported(analysis::artifact().as_deref()))
                .tooltip(crate::controls::hint_tooltip(|| {
                    package_tooltip(analysis::artifact().as_deref())
                }))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            },
        ))
}

#[cfg(test)]
#[derive(Clone, Copy)]
struct Model {
    disk: Signal<Vec<Arc<BuildAnalysis>>>,
    imported: Signal<Vec<Arc<BuildAnalysis>>>,
    index: Signal<usize>,
    error: Signal<String>,
    busy: Signal<bool>,
}

#[cfg(test)]
#[derive(Clone, Copy)]
struct LocalViewSignals {
    history_open: Signal<bool>,
    mode: Signal<usize>,
    group: Signal<usize>,
    query: Signal<String>,
    chosen_task: Signal<Option<usize>>,
    log_level: Signal<usize>,
    log_filter: Signal<String>,
    compare_baseline: Signal<Option<usize>>,
}

#[cfg(test)]
impl LocalViewSignals {
    fn new(history_open: Signal<bool>) -> Self {
        Self {
            history_open,
            mode: signal(0usize),
            group: signal(0usize),
            query: signal(String::new()),
            chosen_task: signal(None::<usize>),
            log_level: signal(0usize),
            log_filter: signal(String::new()),
            compare_baseline: signal(None::<usize>),
        }
    }
}

#[derive(Clone, Copy)]
struct AnalyzerStore {
    persistent: bool,
    #[cfg(test)]
    model: Option<Model>,
    #[cfg(test)]
    view: Option<LocalViewSignals>,
}

impl AnalyzerStore {
    fn persistent() -> Self {
        Self {
            persistent: true,
            #[cfg(test)]
            model: None,
            #[cfg(test)]
            view: None,
        }
    }

    #[cfg(test)]
    fn test_model(self) -> Option<Model> {
        if self.persistent { None } else { self.model }
    }

    #[cfg(test)]
    fn test_view(self) -> Option<LocalViewSignals> {
        if self.persistent { None } else { self.view }
    }

    #[cfg(test)]
    fn from_local(model: Model) -> Self {
        Self {
            persistent: false,
            model: Some(model),
            view: Some(LocalViewSignals::new(signal(true))),
        }
    }

    #[cfg(test)]
    fn ephemeral(history: Signal<bool>) -> Self {
        Self {
            persistent: false,
            model: None,
            view: Some(LocalViewSignals::new(history)),
        }
    }

    fn all_reports(self) -> Vec<Arc<BuildAnalysis>> {
        if self.persistent {
            return analysis::all_reports();
        }
        #[cfg(test)]
        if let Some(model) = self.model {
            let mut history = model.imported.get();
            history.extend(analysis::history());
            history.extend(model.disk.get());
            return history;
        }
        Vec::new()
    }

    fn active_index(self, reports: &[Arc<BuildAnalysis>]) -> usize {
        if self.persistent {
            return analysis::selected_index(reports);
        }
        #[cfg(test)]
        if let Some(model) = self.model {
            return model.index.get();
        }
        0
    }

    fn select_report(
        self,
        #[cfg_attr(not(test), allow(unused_variables))] index: usize,
        report: &Arc<BuildAnalysis>,
    ) {
        if self.persistent {
            analysis::select_report(report);
        }
        #[cfg(test)]
        if let Some(model) = self.test_model() {
            model.index.set(index);
        }
        #[cfg(test)]
        if let Some(view) = self.test_view() {
            view.chosen_task.set(None);
            view.compare_baseline.set(None);
        }
    }

    fn error(self) -> String {
        if self.persistent {
            return analysis::load_error();
        }
        #[cfg(test)]
        if let Some(model) = self.model {
            return model.error.get();
        }
        String::new()
    }

    fn busy(self) -> bool {
        if self.persistent {
            return analysis::load_busy();
        }
        #[cfg(test)]
        if let Some(model) = self.model {
            return model.busy.get();
        }
        false
    }

    fn history_open(self) -> bool {
        if self.persistent {
            return analysis::view_state().history_open;
        }
        #[cfg(test)]
        if let Some(view) = self.view {
            return view.history_open.get();
        }
        true
    }

    fn set_history_open(self, open: bool) {
        if self.persistent {
            analysis::set_history_open(open);
        }
        #[cfg(test)]
        if let Some(view) = self.test_view() {
            view.history_open.set(open);
        }
    }

    fn toggle_history(self) {
        if self.persistent {
            analysis::toggle_history_open();
        }
        #[cfg(test)]
        if let Some(view) = self.test_view() {
            view.history_open.update(|v| *v = !*v);
        }
    }

    fn mode(self) -> usize {
        if self.persistent {
            return analysis::view_state().mode;
        }
        #[cfg(test)]
        if let Some(view) = self.view {
            return view.mode.get();
        }
        0
    }

    fn set_mode(self, mode: usize) {
        if self.persistent {
            analysis::set_mode(mode);
        }
        #[cfg(test)]
        if let Some(view) = self.test_view() {
            view.mode.set(mode);
        }
    }

    fn group(self) -> usize {
        if self.persistent {
            return analysis::view_state().group;
        }
        #[cfg(test)]
        if let Some(view) = self.view {
            return view.group.get();
        }
        0
    }

    fn set_group(self, group: usize) {
        if self.persistent {
            analysis::set_group(group);
        }
        #[cfg(test)]
        if let Some(view) = self.test_view() {
            view.group.set(group);
        }
    }

    fn query(self) -> String {
        if self.persistent {
            return analysis::view_state().query;
        }
        #[cfg(test)]
        if let Some(view) = self.view {
            return view.query.get();
        }
        String::new()
    }

    fn set_query(self, query: String) {
        #[cfg(not(test))]
        analysis::set_query(query);
        #[cfg(test)]
        if self.persistent {
            analysis::set_query(query);
        } else if let Some(view) = self.view {
            view.query.set(query);
        }
    }

    fn chosen_task(self) -> Option<usize> {
        if self.persistent {
            return analysis::view_state().chosen_task;
        }
        #[cfg(test)]
        if let Some(view) = self.view {
            return view.chosen_task.get();
        }
        None
    }

    fn set_chosen_task(self, chosen: Option<usize>) {
        if self.persistent {
            analysis::set_chosen_task(chosen);
        }
        #[cfg(test)]
        if let Some(view) = self.test_view() {
            view.chosen_task.set(chosen);
        }
    }

    fn toggle_chosen_task(self, index: usize) {
        if self.persistent {
            analysis::toggle_chosen_task(index);
        }
        #[cfg(test)]
        if let Some(view) = self.test_view() {
            view.chosen_task
                .update(|current| *current = (*current != Some(index)).then_some(index));
        }
    }

    fn log_level(self) -> usize {
        if self.persistent {
            return analysis::view_state().log_level;
        }
        #[cfg(test)]
        if let Some(view) = self.view {
            return view.log_level.get();
        }
        0
    }

    fn set_log_level(self, level: usize) {
        if self.persistent {
            analysis::set_log_level(level);
        }
        #[cfg(test)]
        if let Some(view) = self.test_view() {
            view.log_level.set(level);
        }
    }

    fn log_filter(self) -> String {
        if self.persistent {
            return analysis::view_state().log_filter;
        }
        #[cfg(test)]
        if let Some(view) = self.view {
            return view.log_filter.get();
        }
        String::new()
    }

    fn set_log_filter(self, filter: String) {
        #[cfg(not(test))]
        analysis::set_log_filter(filter);
        #[cfg(test)]
        if self.persistent {
            analysis::set_log_filter(filter);
        } else if let Some(view) = self.view {
            view.log_filter.set(filter);
        }
    }

    fn compare_baseline(self) -> Option<usize> {
        if self.persistent {
            return analysis::view_state().compare_baseline;
        }
        #[cfg(test)]
        if let Some(view) = self.view {
            return view.compare_baseline.get();
        }
        None
    }

    fn set_compare_baseline(self, baseline: Option<usize>) {
        if self.persistent {
            analysis::set_compare_baseline(baseline);
        }
        #[cfg(test)]
        if let Some(view) = self.test_view() {
            view.compare_baseline.set(baseline);
        }
    }

    fn finish_persistent_load(
        ticket: &analysis::LoadTicket,
        import: bool,
        result: Result<Vec<BuildAnalysis>, String>,
    ) {
        match result {
            Ok(data) => {
                if import {
                    let _ = analysis::commit_imported(ticket, data);
                } else {
                    let _ = analysis::commit_disk(ticket, data);
                }
            }
            Err(e) => analysis::fail_load(ticket, e),
        }
    }

    fn load(self, import: bool) {
        let ticket = if self.persistent {
            Some(analysis::begin_load())
        } else {
            #[cfg(test)]
            if let Some(model) = self.model {
                model.error.set(String::new());
                model.busy.set(true);
            }
            None
        };
        let root = ticket
            .as_ref()
            .map_or_else(store::current_project_root, |t| t.root.clone());
        let build = app_services().build;
        spawn(async move {
            let path = if import {
                let dialog = OpenDialog::files()
                    .title(nsh_core::t!("analysis.import"))
                    .filter(FileFilter::new("JSON", ["json"]));
                match pick_paths(dialog).await {
                    Ok(Some(paths)) => paths.into_iter().next(),
                    Ok(None) => {
                        if let Some(t) = ticket.as_ref() {
                            analysis::finish_load_cancelled(t);
                        }
                        #[cfg(test)]
                        if let Some(model) = self.test_model() {
                            model.busy.set(false);
                        }
                        return;
                    }
                    Err(e) => {
                        if let Some(t) = ticket.as_ref() {
                            analysis::fail_load(t, e.to_string());
                        }
                        #[cfg(test)]
                        if let Some(model) = self.test_model() {
                            model.error.set(e.to_string());
                            model.busy.set(false);
                        }
                        return;
                    }
                }
            } else {
                None
            };
            let load_root = root.clone();
            let result = blocking(move || match path {
                Some(p) => build.analyze_trace(&p).map(|r| vec![r]),
                None => build.build_history(&load_root),
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r.map_err(|e| e.to_string()));
            #[cfg(not(test))]
            if let Some(t) = ticket.as_ref() {
                Self::finish_persistent_load(t, import, result);
            }
            #[cfg(test)]
            if let Some(t) = ticket.as_ref() {
                Self::finish_persistent_load(t, import, result);
            } else if let Some(model) = self.model {
                model.busy.set(false);
                if root != store::current_project_root() {
                    return;
                }
                match result {
                    Ok(data) => {
                        let items = data.into_iter().map(Arc::new);
                        if import {
                            model.imported.update(|v| {
                                v.splice(0..0, items);
                                v.truncate(20);
                            });
                        } else {
                            model.disk.set(items.collect());
                        }
                        model.index.set(0);
                        if let Some(view) = self.view {
                            view.chosen_task.set(None);
                            view.compare_baseline.set(None);
                        }
                    }
                    Err(e) => model.error.set(e),
                }
            }
        });
    }
}

#[derive(Clone, Copy)]
struct OutcomeStyle {
    icon: Lucide,
    tone: fn() -> AdaptiveColor,
    badge_bg: fn() -> AdaptiveColor,
    badge_border: fn() -> AdaptiveColor,
    label_key: &'static str,
    hint_key: &'static str,
    test_slug: &'static str,
}

fn outcome_style(outcome: BuildOutcome) -> OutcomeStyle {
    match outcome {
        BuildOutcome::Succeeded => OutcomeStyle {
            icon: Lucide::Check,
            tone: || crate::icons::Tone::Success.color(),
            badge_bg: || crate::icons::Tone::Success.color().opacity(0.12),
            badge_border: || crate::icons::Tone::Success.color().opacity(0.28),
            label_key: "analysis.outcome_succeeded",
            hint_key: "analysis.outcome_succeeded_hint",
            test_slug: "succeeded",
        },
        BuildOutcome::Failed => OutcomeStyle {
            icon: Lucide::CircleX,
            tone: || theme().destructive,
            badge_bg: || theme().destructive.opacity(0.12),
            badge_border: || theme().destructive.opacity(0.28),
            label_key: "analysis.outcome_failed",
            hint_key: "analysis.outcome_failed_hint",
            test_slug: "failed",
        },
        BuildOutcome::Unknown => OutcomeStyle {
            icon: Lucide::Clock,
            tone: || crate::icons::Tone::Neutral.color(),
            badge_bg: || theme().muted,
            badge_border: || theme().border,
            label_key: "analysis.outcome_unknown",
            hint_key: "analysis.outcome_unknown_hint",
            test_slug: "unknown",
        },
    }
}

fn status_icon(outcome: BuildOutcome, index: usize) -> impl IntoElement {
    let spec = outcome_style(outcome);
    view()
        .test_id(&format!(
            "analysis.history-status-{index}-{}",
            spec.test_slug
        ))
        .accessible(true)
        .label(tr(spec.hint_key))
        .tooltip(crate::controls::hint_tooltip(tr(spec.hint_key)))
        .flex_shrink_0()
        .child(lucide_icon(spec.icon, 15., move || color((spec.tone)())))
}

fn status_badge(outcome: BuildOutcome) -> impl IntoElement {
    let spec = outcome_style(outcome);
    view()
        .test_id(&format!("analysis.detail-status-{}", spec.test_slug))
        .accessible(true)
        .label(tr(spec.hint_key))
        .tooltip(crate::controls::hint_tooltip(tr(spec.hint_key)))
        .h(px(22.))
        .px_2()
        .flex_row()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        .rounded_full()
        .bg(spec.badge_bg)
        .border_1()
        .border_color(spec.badge_border)
        .child(lucide_icon(spec.icon, 13., move || color((spec.tone)())))
        .child(
            text(tr(spec.label_key))
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(spec.tone),
        )
}
pub(super) fn panel() -> impl IntoElement {
    let should_load = analysis::ensure_session();
    let store = AnalyzerStore::persistent();
    if should_load {
        store.load(false);
    }
    analyzer_with(store)
}

#[cfg(test)]
fn analyzer(model: Model) -> impl IntoElement {
    analyzer_with(AnalyzerStore::from_local(model))
}

fn analyzer_with(store: AnalyzerStore) -> impl IntoElement {
    let narrow = signal(false);
    let all = computed(move || store.all_reports());
    let active_index = computed(move || store.active_index(&all.get()));
    let left = column()
        .flex_1()
        .child(
            row()
                .h(px(36.))
                .px_2()
                .child(
                    text(tr("analysis.history"))
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(13.))
                        .truncate()
                        .text_color(|| theme().foreground),
                )
                .child(
                    icon_button(
                        Lucide::FolderOpen,
                        tr("analysis.import"),
                        || false,
                        move || store.load(true),
                    )
                    .test_id("analysis.import")
                    .disabled(move || store.busy()),
                )
                .child(
                    icon_button(
                        Lucide::RefreshCw,
                        tr("explorer.refresh"),
                        || false,
                        move || store.load(false),
                    )
                    .test_id("analysis.refresh")
                    .disabled(move || store.busy()),
                ),
        )
        .child(when(
            move || narrow.get() && !store.error().is_empty(),
            move || super::error_banner(move || store.error().into()),
        ))
        .child(when(
            move || narrow.get() && store.busy(),
            || label(tr("analysis.loading")),
        ))
        .child(when(
            move || all.with(Vec::is_empty) && !store.busy(),
            empty,
        ))
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .style_when(move || all.with(Vec::is_empty), |s| s.hidden())
                .child(column().px_1().child(each(
                    move || all.get().into_iter().enumerate().collect::<Vec<_>>(),
                    |(i, report)| (*i, Arc::as_ptr(report) as usize),
                    move |item, _| {
                        let (index, r) = item.get_untracked();
                        let selected = move || active_index.get() == index;
                        let spec = outcome_style(r.outcome);
                        let title = if r.finished.is_empty() {
                            format!("{} · {} ms", tr(spec.label_key)(), r.elapsed_ms)
                        } else {
                            format!("{} · {}", r.finished, tr(spec.label_key)())
                        };
                        let report_ref = r.clone();
                        button()
                            .w_full()
                            .h(px(46.))
                            .px_2()
                            .flex_row()
                            .gap_2()
                            .items_center()
                            .rounded(px(5.))
                            .bg(move || {
                                if selected() {
                                    theme().ring.opacity(0.20)
                                } else {
                                    AdaptiveColor::TRANSPARENT
                                }
                            })
                            .hover(|s| s.bg(|| theme().accent))
                            .test_id("analysis.history-entry")
                            .selected(selected)
                            .on_press(move || {
                                store.select_report(index, &report_ref);
                                if narrow.get_untracked() {
                                    store.set_history_open(false);
                                }
                            })
                            .child(lucide_icon(Lucide::Hammer, 15., || {
                                color(theme().muted_foreground)
                            }))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex_col()
                                    .child(
                                        text(r.name.clone())
                                            .text_size(px(12.5))
                                            .text_color(|| theme().foreground)
                                            .truncate(),
                                    )
                                    .child(
                                        text(title)
                                            .truncate()
                                            .text_size(px(11.5))
                                            .text_color(|| theme().muted_foreground),
                                    ),
                            )
                            .child(status_icon(r.outcome, index))
                    },
                ))),
        );
    let right = column()
        .flex_1()
        .child(when(
            move || !narrow.get() && !store.error().is_empty(),
            move || super::error_banner(move || store.error().into()),
        ))
        .child(dynamic(move || {
            let reports = all.get();
            let index = store.active_index(&reports);
            let Some(report) = reports.get(index).cloned() else {
                return if store.busy() {
                    label(tr("analysis.loading")).into_element()
                } else {
                    column()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .child(
                            text(tr("analysis.none"))
                                .text_size(px(13.))
                                .text_color(|| theme().muted_foreground),
                        )
                        .into_element()
                };
            };
            detail_with(report, all, store).into_element()
        }));
    view()
        .test_id("build-analysis")
        .on_layout(move |bounds: &Bounds<Points>| narrow.set(bounds.size.width < px(470.)))
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .w_full()
        .bg(|| theme().background)
        .child(
            h_resizable()
                .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                .child(
                    resizable_panel()
                        .visible(move || store.history_open() || all.with(Vec::is_empty))
                        .size(Some(px(258.)))
                        .min_size(px(173.))
                        .child(left),
                )
                .child(
                    resizable_panel()
                        .visible(move || {
                            !narrow.get() || (!store.history_open() && !all.with(Vec::is_empty))
                        })
                        .min_size(px(175.))
                        .child(right),
                ),
        )
}

fn choices(
    options: &'static [&'static str],
    selected: impl Fn() -> usize + Copy + 'static,
    on_select: impl Fn(usize) + Copy + 'static,
    test_id: &'static str,
) -> impl IntoElement {
    let mut menu = popup_menu().trigger(
        view()
            .test_id(test_id)
            .accessible(true)
            .focusable(true)
            .flex_row()
            .items_center()
            .gap_2()
            .px_2()
            .h(px(25.))
            .border_1()
            .border_color(|| theme().border)
            .rounded(px(3.))
            .hover(|s| {
                s.bg(|| theme().accent)
                    .border_color(|| theme().ring.opacity(0.65))
            })
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .child(label(move || tr(options[selected()])()))
            .child(lucide_icon(Lucide::ChevronDown, 14., || {
                color(theme().muted_foreground)
            })),
    );
    for (i, &key) in options.iter().enumerate() {
        menu = menu.child(icon_menu_radio_action(
            move || selected() == i,
            tr(key),
            move || on_select(i),
        ));
    }
    menu
}

const MODES: [&str; 5] = [
    "analysis.overview",
    "analysis.tasks",
    "analysis.insights",
    "analysis.plugins",
    "analysis.compare",
];

#[cfg(test)]
fn detail(
    report: Arc<BuildAnalysis>,
    history: Signal<bool>,
    all: Memo<Vec<Arc<BuildAnalysis>>>,
) -> impl IntoElement {
    detail_with(report, all, AnalyzerStore::ephemeral(history))
}

fn detail_with(
    report: Arc<BuildAnalysis>,
    all: Memo<Vec<Arc<BuildAnalysis>>>,
    store: AnalyzerStore,
) -> impl IntoElement {
    let data = signal(report.clone());
    let mut head = row()
        .test_id("analysis.detail-head")
        .flex_wrap()
        .px_2()
        .py_1()
        .border_b_1()
        .border_color(|| theme().border)
        .child(dynamic(move || {
            let icon = if store.history_open() {
                Lucide::ChevronLeft
            } else {
                Lucide::ChevronRight
            };
            icon_button(
                icon,
                tr("analysis.history"),
                || false,
                move || store.toggle_history(),
            )
            .test_id("toggle-build-history")
            .into_element()
        }))
        .child(
            text(report.name.clone())
                .test_id("analysis.detail-title")
                .max_w(relative(0.8))
                .truncate()
                .tooltip(crate::controls::hint_tooltip(SharedString::from(
                    report.name.clone(),
                )))
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().foreground),
        )
        .child((!report.finished.is_empty()).then(|| {
            text(report.finished.clone())
                .max_w(relative(0.85))
                .truncate()
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground)
        }))
        .child(status_badge(report.outcome))
        .child(choices(
            &MODES,
            move || store.mode(),
            move |v| store.set_mode(v),
            "analysis.mode",
        ))
        .child(when(
            move || store.mode() == 1,
            move || {
                view()
                    .flex_row()
                    .flex_wrap()
                    .min_w(px(0.))
                    .max_w(relative(1.))
                    .items_center()
                    .gap_2()
                    .child(label(tr("analysis.group")))
                    .child(choices(
                        &["analysis.ungrouped", "analysis.module", "analysis.category"],
                        move || store.group(),
                        move |v| store.set_group(v),
                        "analysis.group-mode",
                    ))
                    .child(
                        text_field()
                            .test_id("analysis.task-filter")
                            .w(px(132.))
                            .placeholder(tr_string("analysis.search"))
                            .value(move || store.query())
                            .on_change(move |s: &str| {
                                if s != store.query() {
                                    store.set_query(s.to_owned());
                                    store.set_chosen_task(None);
                                }
                            }),
                    )
            },
        ));
    if let Some(path) = report.artifact.clone() {
        let tip_path = path.clone();
        let disabled = !analysis::artifact_supported(Some(&path));
        head = head.child(
            icon_button(
                Lucide::Package,
                tr("analysis.package"),
                || false,
                move || analysis::open_package(path.clone()),
            )
            .test_id("analysis.artifact-open")
            .disabled(move || disabled)
            .tooltip(crate::controls::hint_tooltip(move || {
                package_tooltip(Some(&tip_path))
            }))
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring)),
        );
    }
    column()
        .flex_1()
        .child(head)
        .child(when(
            move || store.mode() == 0,
            move || overview(data.get_untracked(), store),
        ))
        .child(when(move || store.mode() == 1, move || tasks(data, store)))
        .child(when(
            move || store.mode() == 2,
            move || insights_view(data.get_untracked()),
        ))
        .child(when(
            move || store.mode() == 3,
            move || plugins_view(data.get_untracked()),
        ))
        .child(when(
            move || store.mode() == 4,
            move || compare_view(data.get_untracked(), all, store),
        ))
}

fn overview(report: Arc<BuildAnalysis>, store: AnalyzerStore) -> impl IntoElement {
    let mut meta = column().gap_1();
    if !report.command.is_empty() {
        let command = report.command.clone();
        meta = meta
            .child(
                row()
                    .child(label(tr("analysis.command")))
                    .child(icon_button(
                        Lucide::Copy,
                        tr("terminal.copy"),
                        || false,
                        move || {
                            drop(set_clipboard_text(command.clone()));
                        },
                    )),
            )
            .child(
                text(report.command.clone())
                    .w_full()
                    .truncate()
                    .text_size(px(12.))
                    .tooltip(crate::controls::hint_tooltip(SharedString::from(
                        report.command.clone(),
                    )))
                    .text_color(|| theme().foreground),
            );
    }
    for (tool, version) in &report.versions {
        meta = meta.child(label(format!("{tool}    {version}")));
    }
    let critical_ms = report
        .critical_path()
        .into_iter()
        .map(|index| report.tasks[index].elapsed_ms)
        .sum::<u64>();
    let cached = report
        .tasks
        .iter()
        .filter(|task| !task.nested && task.effective_status().is_cached())
        .count();
    let metric = |key: &'static str, value: String| {
        column()
            .min_w(px(104.))
            .gap_0p5()
            .child(label(tr(key)))
            .child(
                text(value)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(13.))
                    .text_color(|| theme().foreground),
            )
    };
    let categories = report.category_breakdown();
    let mut body = column().p_3().gap_3().child(
        view()
            .w_full()
            .flex_row()
            .flex_wrap()
            .gap_3()
            .child(
                column()
                    .min_w(px(132.))
                    .w(relative(0.35))
                    .gap_1()
                    .child(label(tr("analysis.duration")))
                    .child(
                        text(format!("{} ms", report.elapsed_ms))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14.))
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        button()
                            .h(px(24.))
                            .px_1p5()
                            .flex_row()
                            .items_center()
                            .justify_start()
                            .gap_1()
                            .rounded(px(4.))
                            .hover(|s| s.bg(|| theme().accent))
                            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                            .on_press(move || store.set_mode(1))
                            .child(
                                text(tr("analysis.tasks"))
                                    .text_color(crate::theme::link)
                                    .text_size(px(12.)),
                            )
                            .child(lucide_icon(Lucide::ChevronRight, 12., || {
                                color(theme().ring)
                            })),
                    ),
            )
            .child(metric(
                "analysis.critical_path",
                format!("{critical_ms} ms"),
            ))
            .child(metric(
                "analysis.cached",
                format!(
                    "{cached}/{}",
                    report.tasks.iter().filter(|t| !t.nested).count()
                ),
            ))
            .child(
                (!report.command.is_empty() || !report.versions.is_empty())
                    .then(|| meta.flex_1().min_w(px(150.))),
            ),
    );
    body = body.child(
        column()
            .gap_2()
            .child(label(tr("analysis.breakdown")))
            .child(duration_chart(&categories, 8, "analysis.category")),
    );
    let saves = report
        .insights()
        .iter()
        .filter(|insight| insight.kind == BuildInsightKind::CacheMiss)
        .map(|insight| insight.saved_ms)
        .sum::<u64>();
    if saves > 0 {
        body = body.child(
            row()
                .h(px(26.))
                .px_2()
                .rounded(px(4.))
                .bg(|| crate::theme::warning().opacity(0.12))
                .child(lucide_icon(Lucide::Sparkles, 14., || {
                    color(crate::theme::warning())
                }))
                .child(label(format!(
                    "{} · {} ms",
                    tr_string("analysis.cache_saving")(),
                    saves
                ))),
        );
    }
    let mut totals = BTreeMap::<String, u64>::new();
    for task in report.tasks.iter().filter(|t| !t.nested) {
        let stage = if task.category.is_empty() {
            &task.task
        } else {
            &task.category
        };
        let value = totals.entry(stage.clone()).or_default();
        *value = value.saturating_add(task.elapsed_ms);
    }
    let total = totals.values().map(|v| *v as f64).sum::<f64>().max(1.);
    let mut stages = totals.into_iter().collect::<Vec<_>>();
    stages.sort_by_key(|(_, ms)| std::cmp::Reverse(*ms));
    for (name, ms) in stages {
        body = body.child(bar(name, ms, ms as f64 / total));
    }
    scroll().flex_1().min_h(px(0.)).w_full().child(body)
}

fn palette_color(index: usize) -> AdaptiveColor {
    const ROLES: [&str; 6] = [
        "link-foreground",
        "icon-success",
        "icon-warning",
        "icon-data",
        "destructive",
        "icon-code",
    ];
    crate::theme::role(ROLES[index % ROLES.len()])
}

fn display_name(name: &str) -> String {
    if name.trim().is_empty() {
        tr_string("analysis.other")()
    } else {
        name.to_owned()
    }
}

fn donut(items: &[BuildPluginShare], size: f32) -> impl IntoElement {
    let shares = items
        .iter()
        .map(|item| item.share.clamp(0.0, 1.0))
        .collect::<Vec<f32>>();
    canvas(move || {
        let mut painter = Painter::new();
        let center = size / 2.;
        let radius = size * 0.36;
        let thickness = size * 0.18;
        painter = painter
            .begin_path()
            .arc(center, center, radius, 0.0f32, std::f32::consts::TAU)
            .stroke_color(color(theme().border))
            .line_width(thickness)
            .stroke();
        let mut start = -std::f32::consts::FRAC_PI_2;
        for (index, share) in shares.iter().enumerate() {
            if *share <= 0.0 {
                continue;
            }
            let sweep = share * std::f32::consts::TAU;
            if sweep < 0.002 {
                continue;
            }
            let gap = (sweep * 0.02).min(0.04);
            painter = painter
                .begin_path()
                .arc(center, center, radius, start + gap, start + sweep - gap)
                .stroke_color(color(palette_color(index)))
                .line_width(thickness)
                .stroke();
            start += sweep;
        }
        painter
    })
    .test_id("analysis.donut")
    .w(px(size))
    .h(px(size))
    .flex_shrink_0()
}

fn duration_chart(items: &[BuildPluginShare], limit: usize, prefix: &'static str) -> View {
    if items.is_empty() {
        return view().w_full().child(
            text(tr("analysis.none"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    }
    let mut legend_rows = column().flex_1().min_w(px(120.)).gap_1();
    for (index, item) in items.iter().take(limit).enumerate() {
        legend_rows = legend_rows.child(
            view()
                .test_id(&format!("{prefix}-{index}"))
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    view()
                        .w(px(10.))
                        .h(px(10.))
                        .flex_shrink_0()
                        .rounded(px(2.))
                        .bg(move || palette_color(index)),
                )
                .child(
                    text(display_name(&item.name))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(format!(
                        "{} ms · {:.1}%",
                        item.elapsed_ms,
                        item.share * 100.
                    ))
                    .flex_shrink_0()
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground),
                ),
        );
    }
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_3()
        .child(donut(items, 132.))
        .child(legend_rows)
}

#[derive(Clone, Copy)]
struct TreemapRect {
    index: usize,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

fn treemap_layout(items: &[BuildPluginShare], width: f32, height: f32) -> Vec<TreemapRect> {
    fn place(
        indices: &[usize],
        items: &[BuildPluginShare],
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        out: &mut Vec<TreemapRect>,
    ) {
        if indices.is_empty() {
            return;
        }
        if indices.len() == 1 {
            out.push(TreemapRect {
                index: indices[0],
                x,
                y,
                w: w.max(0.),
                h: h.max(0.),
            });
            return;
        }
        let weight = |index: usize| items[index].elapsed_ms.max(1) as f32;
        let total: f32 = indices.iter().map(|&i| weight(i)).sum();
        let mut acc = 0.0;
        let mut split = indices.len() / 2;
        for (position, &index) in indices.iter().enumerate() {
            acc += weight(index);
            if acc >= total * 0.5 && position + 1 < indices.len() {
                split = position + 1;
                break;
            }
        }
        let split = split.clamp(1, indices.len() - 1);
        let first_total: f32 = indices[..split].iter().map(|&i| weight(i)).sum();
        let ratio = (first_total / total.max(1.0)).clamp(0.05, 0.95);
        if w >= h {
            let first_w = w * ratio;
            place(&indices[..split], items, x, y, first_w, h, out);
            place(
                &indices[split..],
                items,
                x + first_w,
                y,
                w - first_w,
                h,
                out,
            );
        } else {
            let first_h = h * ratio;
            place(&indices[..split], items, x, y, w, first_h, out);
            place(
                &indices[split..],
                items,
                x,
                y + first_h,
                w,
                h - first_h,
                out,
            );
        }
    }
    let mut order = (0..items.len()).collect::<Vec<_>>();
    order.sort_by(|&a, &b| items[b].elapsed_ms.cmp(&items[a].elapsed_ms));
    let mut out = Vec::new();
    place(&order, items, 0., 0., width, height, &mut out);
    out
}

fn treemap(items: &[BuildPluginShare], height: f32) -> View {
    let data = items.to_vec();
    let width = signal(560f32);
    view()
        .test_id("analysis.treemap")
        .w_full()
        .on_layout(move |bounds: &Bounds<Points>| {
            let measured = bounds.size.width.0;
            if measured > 1. && (measured - width.get_untracked()).abs() > 0.5 {
                width.set(measured);
            }
        })
        .child(
            canvas(move || {
                let width = width.get().max(1.);
                let mut painter = Painter::new()
                    .fill_color(color(theme().muted))
                    .fill_rect(0., 0., width, height);
                for rect in treemap_layout(&data, width, height) {
                    let color = color(palette_color(rect.index)).opacity(0.82);
                    painter = painter.fill_color(color).fill_rect(
                        rect.x + 1.,
                        rect.y + 1.,
                        (rect.w - 2.).max(0.),
                        (rect.h - 2.).max(0.),
                    );
                }
                painter
            })
            .w_full()
            .h(px(height)),
        )
}

fn insights_view(report: Arc<BuildAnalysis>) -> impl IntoElement {
    let insights = report.insights();
    let mut cards = column().w_full().gap_2();
    if insights.is_empty() {
        cards = cards.child(
            view().p_3().child(
                text(tr("analysis.no_insights"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            ),
        );
    }
    for (index, insight) in insights.iter().enumerate() {
        cards = cards.child(insight_card(index, insight));
    }
    let warnings = report
        .logs
        .iter()
        .filter(|(kind, line)| {
            matches!(analysis::effective_log_level(kind, line), "warn" | "error")
        })
        .map(|(_, line)| line.clone())
        .collect::<Vec<_>>();
    let mut warning_list = column().w_full().gap_1();
    if warnings.is_empty() {
        warning_list = warning_list.child(
            text(tr("analysis.no_warnings"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    }
    for (index, line) in warnings.iter().take(30).enumerate() {
        warning_list = warning_list.child(
            view()
                .test_id(&format!("analysis.warning-{index}"))
                .w_full()
                .px_2()
                .py_1()
                .rounded(px(4.))
                .bg(|| theme().muted)
                .child(
                    text(line.clone())
                        .w_full()
                        .truncate()
                        .text_size(px(11.5))
                        .tooltip(crate::controls::hint_tooltip(SharedString::from(
                            line.clone(),
                        )))
                        .text_color(|| theme().foreground),
                ),
        );
    }
    scroll()
        .test_id("analysis.insights")
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .child(
            column()
                .p_3()
                .gap_3()
                .child(label(tr("analysis.insights")))
                .child(cards)
                .child(label(tr("analysis.warnings")))
                .child(warning_list),
        )
}

fn insight_title(insight: &BuildInsight) -> String {
    match insight.kind {
        BuildInsightKind::FailedTask => tr_string("analysis.insight_failed_task")(),
        BuildInsightKind::CacheMiss => tr_string("analysis.insight_cache_miss")(),
        BuildInsightKind::AlwaysRun => tr_string("analysis.insight_always_run")(),
        BuildInsightKind::DaemonMemory => tr_string("analysis.insight_daemon_memory")(),
        BuildInsightKind::SlowTask => tr_string("analysis.insight_slow_task")(),
        BuildInsightKind::PluginShare => tr_string("analysis.insight_plugin_share")(),
        BuildInsightKind::CacheHit => tr_string("analysis.insight_cache_hit")(),
        BuildInsightKind::Other => tr_string("analysis.insights")(),
    }
}

fn insight_detail(insight: &BuildInsight) -> String {
    let mut parts = Vec::new();
    match insight.kind {
        BuildInsightKind::CacheMiss | BuildInsightKind::SlowTask => {
            if !insight.task.is_empty() {
                parts.push(insight.task.clone());
            }
            parts.push(format!(
                "{} {} ms",
                tr_string("analysis.duration")(),
                insight.elapsed_ms
            ));
            if !insight.reason.is_empty() {
                parts.push(format!(
                    "{}: {}",
                    tr_string("analysis.reason")(),
                    insight.reason
                ));
            }
        }
        BuildInsightKind::AlwaysRun => {
            parts.push(insight.task.clone());
            parts.push(tr_string("analysis.insight_runs_every_build")());
            parts.push(format!("{} ms", insight.elapsed_ms));
        }
        BuildInsightKind::DaemonMemory => {
            parts.push(format!(
                "{} / {} MB",
                insight.memory_mb.unwrap_or(insight.elapsed_ms),
                insight.memory_limit_mb.unwrap_or_default()
            ));
        }
        BuildInsightKind::PluginShare => {
            parts.push(display_name(&insight.plugin));
            let share = if insight.total_ms > 0 {
                insight.elapsed_ms as f32 * 100. / insight.total_ms as f32
            } else {
                0.
            };
            parts.push(format!("{:.1}%", share));
            parts.push(format!("{} ms", insight.elapsed_ms));
        }
        BuildInsightKind::CacheHit => {
            parts.push(format!(
                "{}: {}",
                tr_string("analysis.tasks")(),
                insight.count
            ));
            parts.push(format!(
                "{}: {} ms",
                tr_string("analysis.insight_saved")(),
                insight.saved_ms
            ));
        }
        BuildInsightKind::FailedTask => {
            parts.push(insight.task.clone());
            parts.push(format!("{} ms", insight.elapsed_ms));
        }
        BuildInsightKind::Other => {}
    }
    parts.join(" · ")
}

fn insight_card(index: usize, insight: &BuildInsight) -> impl IntoElement {
    let tone = match insight.kind {
        BuildInsightKind::FailedTask => crate::icons::Tone::Error,
        BuildInsightKind::CacheMiss
        | BuildInsightKind::AlwaysRun
        | BuildInsightKind::DaemonMemory
        | BuildInsightKind::SlowTask => crate::icons::Tone::Warning,
        BuildInsightKind::PluginShare | BuildInsightKind::CacheHit => crate::icons::Tone::Neutral,
        BuildInsightKind::Other => crate::icons::Tone::Neutral,
    };
    let icon = match insight.kind {
        BuildInsightKind::FailedTask => Lucide::CircleX,
        BuildInsightKind::CacheMiss | BuildInsightKind::CacheHit => Lucide::Database,
        BuildInsightKind::AlwaysRun => Lucide::RefreshCw,
        BuildInsightKind::DaemonMemory => Lucide::Cpu,
        BuildInsightKind::SlowTask => Lucide::Clock,
        BuildInsightKind::PluginShare => Lucide::Blocks,
        BuildInsightKind::Other => Lucide::Sparkles,
    };
    view()
        .test_id(&format!("analysis.insight-{index}"))
        .w_full()
        .flex_row()
        .items_start()
        .gap_2()
        .p_2()
        .rounded(px(5.))
        .border_1()
        .border_color(|| theme().border)
        .child(lucide_icon(icon, 15., move || color(tone.color())))
        .child(
            column()
                .flex_1()
                .gap_0p5()
                .child(
                    text(insight_title(insight))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(insight_detail(insight))
                        .w_full()
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                ),
        )
}

fn plugins_view(report: Arc<BuildAnalysis>) -> impl IntoElement {
    let plugins = report.plugin_breakdown();
    let categories = report.category_breakdown();
    let mut list = column().w_full().gap_1();
    for (index, item) in plugins.iter().enumerate() {
        list = list.child(
            view()
                .test_id(&format!("analysis.plugin-{index}"))
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .h(px(24.))
                .child(
                    view()
                        .w(px(10.))
                        .h(px(10.))
                        .rounded(px(2.))
                        .bg(move || palette_color(index)),
                )
                .child(
                    text(display_name(&item.name))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.)),
                )
                .child(
                    text(format!("{} · {:.1}%", item.elapsed_ms, item.share * 100.))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                ),
        );
    }
    scroll()
        .test_id("analysis.plugins")
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .child(
            column()
                .p_3()
                .gap_3()
                .child(label(tr("analysis.plugins")))
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(donut(&plugins, 148.))
                        .child(
                            column()
                                .flex_1()
                                .min_w(px(0.))
                                .gap_1()
                                .child(label(tr("analysis.plugin_time")))
                                .child(list),
                        ),
                )
                .child(
                    column()
                        .gap_1()
                        .child(label(tr("analysis.plugin_treemap")))
                        .child(treemap(&plugins, 180.)),
                )
                .child(
                    column()
                        .gap_1()
                        .child(label(tr("analysis.category")))
                        .child(duration_chart(&categories, 8, "analysis.plugin-category")),
                ),
        )
}

fn compare_view(
    report: Arc<BuildAnalysis>,
    all: Memo<Vec<Arc<BuildAnalysis>>>,
    store: AnalyzerStore,
) -> impl IntoElement {
    let picker_report = report.clone();
    let table_report = report.clone();
    let picker = dynamic(move || {
        let items = all.get();
        if items.len() < 2 {
            return view()
                .px_3()
                .py_2()
                .child(
                    text(tr("analysis.compare_need_two"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .into_element();
        }
        let default_index = items
            .iter()
            .position(|item| !Arc::ptr_eq(item, &picker_report))
            .unwrap_or(0);
        let selected = store
            .compare_baseline()
            .filter(|index| *index < items.len() && !Arc::ptr_eq(&items[*index], &picker_report))
            .unwrap_or(default_index);
        let selected_label = {
            let item = &items[selected];
            if item.finished.is_empty() {
                format!("{} ({} ms)", item.name, item.elapsed_ms)
            } else {
                format!("{} · {} ms", item.finished, item.elapsed_ms)
            }
        };
        let mut menu = popup_menu().trigger(
            view()
                .test_id("analysis.compare-baseline")
                .accessible(true)
                .focusable(true)
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .h(px(25.))
                .border_1()
                .border_color(|| theme().border)
                .rounded(px(3.))
                .hover(|s| {
                    s.bg(|| theme().accent)
                        .border_color(|| theme().ring.opacity(0.65))
                })
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .child(label(selected_label))
                .child(lucide_icon(Lucide::ChevronDown, 14., || {
                    color(theme().muted_foreground)
                })),
        );
        for (index, item) in items.iter().enumerate() {
            if Arc::ptr_eq(item, &picker_report) {
                continue;
            }
            let name = if item.finished.is_empty() {
                format!("{} ({} ms)", item.name, item.elapsed_ms)
            } else {
                format!("{} · {} ms", item.finished, item.elapsed_ms)
            };
            menu = menu.child(icon_menu_radio_action(
                move || selected == index,
                SharedString::from(name),
                move || store.set_compare_baseline(Some(index)),
            ));
        }
        row()
            .flex_wrap()
            .px_3()
            .py_2()
            .gap_2()
            .child(label(tr("analysis.compare_baseline")))
            .child(menu)
            .child(label(tr("analysis.compare_current")))
            .child(label(picker_report.name.clone()))
            .into_element()
    });
    let table = dynamic(move || {
        let items = all.get();
        if items.len() < 2 {
            return view().into_element();
        }
        let default_index = items
            .iter()
            .position(|item| !Arc::ptr_eq(item, &table_report))
            .unwrap_or(0);
        let selected = store
            .compare_baseline()
            .filter(|index| *index < items.len() && !Arc::ptr_eq(&items[*index], &table_report))
            .unwrap_or(default_index);
        let comparison = BuildComparison::between(&items[selected], &table_report);
        let total_delta = comparison.elapsed_delta_ms();
        let mut rows = column().w_full().gap_0p5();
        for (index, delta) in comparison.tasks.iter().enumerate() {
            let old = delta
                .old_ms
                .map_or_else(|| "—".to_owned(), |ms| format!("{ms} ms"));
            let new = delta
                .new_ms
                .map_or_else(|| "—".to_owned(), |ms| format!("{ms} ms"));
            let delta_ms = delta.delta_ms;
            let sign = if delta_ms > 0 { "+" } else { "" };
            let delta_label = format!("{sign}{delta_ms} ms");
            let delta_color = move || {
                if delta_ms > 0 {
                    theme().destructive
                } else if delta_ms < 0 {
                    crate::theme::success()
                } else {
                    theme().muted_foreground
                }
            };
            rows = rows.child(
                view()
                    .test_id(&format!("analysis.compare-row-{index}"))
                    .w_full()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .h(px(24.))
                    .child(
                        text(delta.key())
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(12.))
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        text(old)
                            .w(px(76.))
                            .flex_shrink_0()
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        text(new)
                            .w(px(76.))
                            .flex_shrink_0()
                            .text_size(px(11.5))
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        text(delta_label)
                            .w(px(76.))
                            .flex_shrink_0()
                            .text_size(px(11.5))
                            .text_color(delta_color),
                    ),
            );
        }
        let total_sign = if total_delta > 0 { "+" } else { "" };
        column()
            .w_full()
            .gap_1()
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .h(px(26.))
                    .rounded(px(4.))
                    .bg(|| theme().muted)
                    .child(label(tr("analysis.compare_total")))
                    .child(
                        text(format!(
                            "{} ms → {} ms ({total_sign}{} ms)",
                            comparison.old_elapsed_ms, comparison.new_elapsed_ms, total_delta
                        ))
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                    ),
            )
            .child(
                row()
                    .child(
                        text(tr("analysis.compare_task"))
                            .flex_1()
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        text(tr("analysis.compare_before"))
                            .w(px(76.))
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        text(tr("analysis.compare_after"))
                            .w(px(76.))
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        text(tr("analysis.compare_delta"))
                            .w(px(76.))
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    ),
            )
            .child(rows)
            .into_element()
    });
    scroll()
        .test_id("analysis.compare")
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .child(column().w_full().child(picker).child(table))
}

fn bar(name: String, ms: u64, ratio: f64) -> View {
    row()
        .h(px(23.))
        .child(
            text(name)
                .text_size(px(12.))
                .text_color(|| theme().foreground)
                .w(relative(0.42))
                .truncate(),
        )
        .child(
            view().flex_1().h(px(6.)).bg(|| theme().border).child(
                view()
                    .w(relative(ratio as f32))
                    .h_full()
                    .bg(|| theme().ring),
            ),
        )
        .child(
            text(format!("{ms} ms   {:.1}%", ratio * 100.))
                .w(px(135.))
                .max_w(relative(0.48))
                .truncate()
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
}

pub(super) fn task_name(t: &BuildTaskTiming) -> String {
    if t.module.is_empty() {
        t.task.clone()
    } else {
        format!("{}:{}", t.module, t.task)
    }
}

fn ranked(report: &BuildAnalysis, query: &str, group: usize) -> Vec<usize> {
    let mut ids: Vec<_> = report
        .tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.nested && task_name(t).to_lowercase().contains(query))
        .map(|(i, _)| i)
        .collect();
    ids.sort_by_key(|i| {
        let t = &report.tasks[*i];
        (
            match group {
                1 => &t.module,
                2 => &t.category,
                _ => "",
            },
            std::cmp::Reverse(t.elapsed_ms),
        )
    });
    ids
}

fn state_label(status: BuildTaskStatus) -> String {
    match status {
        BuildTaskStatus::Executed => tr_string("analysis.state_executed")(),
        BuildTaskStatus::UpToDate => tr_string("analysis.state_up_to_date")(),
        BuildTaskStatus::FromCache => tr_string("analysis.state_from_cache")(),
        BuildTaskStatus::Failed => tr_string("analysis.state_failed")(),
        BuildTaskStatus::Skipped => tr_string("analysis.state_skipped")(),
    }
}

const GANTT_LABEL_WIDTH: f32 = 115.;

fn tasks(data: Signal<Arc<BuildAnalysis>>, store: AnalyzerStore) -> impl IntoElement {
    let window = signal(GanttWindow::default());
    let drag = signal(None::<(f32, f32)>);
    let width = signal(0f32);
    let top = column()
        .flex_1()
        .child(
            scroll()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(dynamic(move || {
                    let report = data.get();
                    let query = store.query().to_lowercase();
                    let critical = report.critical_path();
                    let critical_set = critical
                        .iter()
                        .copied()
                        .collect::<std::collections::HashSet<_>>();
                    let mut span = report.elapsed_ms.max(1);
                    for task in &report.tasks {
                        if let Some(start) = task.start_ms {
                            span = span.max(start.saturating_add(task.elapsed_ms));
                        }
                    }
                    let w = window.get();
                    let visible = w.visible_ms(span);
                    let mut rows = column().px_2().gap_1();
                    let range_text = if w.is_full() {
                        format!("0 ms – {span} ms")
                    } else {
                        format!(
                            "{} ms – {} ms ({:.0}%)",
                            visible.0,
                            visible.1,
                            w.span() * 100.
                        )
                    };
                    let toolbar = row()
                        .h(px(28.))
                        .flex_wrap()
                        .child(
                            text(tr("analysis.timeline"))
                                .text_size(px(12.))
                                .text_color(|| theme().foreground),
                        )
                        .child(view().flex_1())
                        .child(
                            text(range_text)
                                .test_id("analysis.gantt-range")
                                .flex_shrink_0()
                                .text_size(px(11.5))
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(
                            icon_button(
                                Lucide::ChevronLeft,
                                tr("analysis.gantt_pan_left"),
                                || false,
                                move || {
                                    window.update(|current| {
                                        *current = current.panned(-current.span() * 0.25)
                                    })
                                },
                            )
                            .test_id("analysis.gantt-pan-left")
                            .disabled(move || window.get().start <= 0.0001),
                        )
                        .child(
                            icon_button(
                                Lucide::ChevronRight,
                                tr("analysis.gantt_pan_right"),
                                || false,
                                move || {
                                    window.update(|current| {
                                        *current = current.panned(current.span() * 0.25)
                                    })
                                },
                            )
                            .test_id("analysis.gantt-pan-right")
                            .disabled(move || window.get().end >= 0.9999),
                        )
                        .child(
                            icon_button(
                                Lucide::ZoomIn,
                                tr("analysis.gantt_zoom_in"),
                                || false,
                                move || {
                                    window.update(|current| *current = current.zoomed(0.75, 0.5))
                                },
                            )
                            .test_id("analysis.gantt-zoom-in")
                            .disabled(move || {
                                window.get().span() <= GanttWindow::MIN_SPAN + 0.0001
                            }),
                        )
                        .child(
                            icon_button(
                                Lucide::ZoomOut,
                                tr("analysis.gantt_zoom_out"),
                                || false,
                                move || {
                                    window.update(|current| *current = current.zoomed(1.25, 0.5))
                                },
                            )
                            .test_id("analysis.gantt-zoom-out")
                            .disabled(move || window.get().is_full()),
                        )
                        .child(
                            icon_button(
                                Lucide::RotateCcw,
                                tr("analysis.gantt_reset"),
                                || false,
                                move || window.set(GanttWindow::default()),
                            )
                            .test_id("analysis.gantt-reset")
                            .disabled(move || window.get().is_full()),
                        );
                    rows = rows.child(toolbar);
                    let mut threads = BTreeMap::new();
                    for (i, t) in report.tasks.iter().enumerate() {
                        if let Some(start) = t.start_ms
                            && task_name(t).to_lowercase().contains(&query)
                            && w.overlaps(start, t.elapsed_ms, span)
                        {
                            threads
                                .entry(t.thread.clone())
                                .or_insert_with(Vec::new)
                                .push((i, t, start));
                        }
                    }
                    if !threads.is_empty() {
                        let mut ruler = view().flex_row().flex_1().justify_between();
                        for i in 0..=4 {
                            let ms =
                                visible.0 + (visible.1.saturating_sub(visible.0)) * i as u64 / 4;
                            ruler = ruler.child(
                                text(format!("{ms} ms"))
                                    .test_id(&format!("analysis.gantt-ruler-{i}"))
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(|| theme().muted_foreground),
                            );
                        }
                        let mut chart_rows = column().w_full().gap_0p5();
                        chart_rows = chart_rows.child(
                            row()
                                .h(px(22.))
                                .child(
                                    text(tr("analysis.thread"))
                                        .w(px(GANTT_LABEL_WIDTH))
                                        .flex_shrink_0()
                                        .truncate()
                                        .text_size(px(11.5))
                                        .text_color(|| theme().muted_foreground),
                                )
                                .child(ruler),
                        );
                        for (thread, items) in threads {
                            let expanded = signal(false);
                            let details = items.iter().map(|(i, _, _)| *i).collect::<Vec<_>>();
                            let mut track = view()
                                .relative()
                                .flex_1()
                                .min_w(px(0.))
                                .h(px(26.))
                                .overflow_hidden()
                                .bg(|| theme().muted);
                            for (i, t, start) in items {
                                let task = task_name(t);
                                let start_fraction = start as f32 / span as f32;
                                let end_fraction =
                                    start.saturating_add(t.elapsed_ms.max(1)) as f32 / span as f32;
                                let clipped_start = start_fraction.max(w.start);
                                let clipped_end = end_fraction.min(w.end);
                                if clipped_end <= clipped_start {
                                    continue;
                                }
                                let left = w.project(clipped_start).clamp(0., 1.);
                                let width_fraction =
                                    ((clipped_end - clipped_start) / w.span()).clamp(0.001, 1.);
                                let cached = t.cached;
                                let state = state_label(t.effective_status());
                                let on_critical = critical_set.contains(&i);
                                let critical_note = if on_critical {
                                    tr_string("analysis.critical_path")()
                                } else {
                                    String::new()
                                };
                                let hint = format!(
                                    "{task}   {} ms   {state}{}",
                                    t.elapsed_ms,
                                    if critical_note.is_empty() {
                                        String::new()
                                    } else {
                                        format!("   {critical_note}")
                                    }
                                );
                                track = track.child(
                                    button()
                                        .test_id(&format!("analysis.gantt-task-{i}"))
                                        .absolute()
                                        .left(relative(left))
                                        .top(px(3.))
                                        .h(px(20.))
                                        .rounded(px(3.))
                                        .w(relative(width_fraction))
                                        .min_w(px(3.))
                                        .overflow_hidden()
                                        .bg(move || {
                                            if store.chosen_task() == Some(i) {
                                                theme().ring.opacity(0.62)
                                            } else if on_critical {
                                                crate::theme::warning().opacity(0.72)
                                            } else if cached {
                                                theme().muted_foreground.opacity(0.28)
                                            } else {
                                                theme().ring.opacity(0.26)
                                            }
                                        })
                                        .hover(|s| s.opacity(0.84))
                                        .selected(move || store.chosen_task() == Some(i))
                                        .on_press(move || store.toggle_chosen_task(i))
                                        .tooltip(crate::controls::hint_tooltip(SharedString::from(
                                            hint,
                                        )))
                                        .child(
                                            text(task)
                                                .text_size(px(11.))
                                                .truncate()
                                                .text_color(|| theme().foreground),
                                        ),
                                );
                            }
                            chart_rows = chart_rows
                                .child(
                                    row()
                                        .child(
                                            button()
                                                .w(px(GANTT_LABEL_WIDTH))
                                                .flex_shrink_0()
                                                .h(px(26.))
                                                .px_1()
                                                .rounded(px(4.))
                                                .flex_row()
                                                .gap_1()
                                                .items_center()
                                                .hover(|s| s.bg(|| theme().accent))
                                                .focus_visible(|s| {
                                                    s.outline(px(2.)).outline_color(|| theme().ring)
                                                })
                                                .on_press(move || expanded.update(|v| *v = !*v))
                                                .child(dynamic(move || {
                                                    lucide_icon(
                                                        if expanded.get() {
                                                            Lucide::ChevronDown
                                                        } else {
                                                            Lucide::ChevronRight
                                                        },
                                                        13.,
                                                        || color(theme().muted_foreground),
                                                    )
                                                    .into_element()
                                                }))
                                                .child(
                                                    text(thread)
                                                        .flex_1()
                                                        .min_w(px(0.))
                                                        .text_size(px(11.5))
                                                        .truncate(),
                                                ),
                                        )
                                        .child(track),
                                )
                                .child(when(
                                    move || expanded.get(),
                                    move || {
                                        let report = data.get_untracked();
                                        let mut list = column().pl_4();
                                        for &i in &details {
                                            let t = &report.tasks[i];
                                            let name = task_name(t);
                                            list = list.child(
                                                button()
                                                    .w_full()
                                                    .h(px(22.))
                                                    .px_1()
                                                    .rounded(px(4.))
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_2()
                                                    .focus_visible(|s| {
                                                        s.outline(px(2.))
                                                            .outline_color(|| theme().ring)
                                                    })
                                                    .on_press(move || store.toggle_chosen_task(i))
                                                    .bg(move || {
                                                        if store.chosen_task() == Some(i) {
                                                            theme().ring.opacity(0.17)
                                                        } else {
                                                            AdaptiveColor::TRANSPARENT
                                                        }
                                                    })
                                                    .hover(|s| s.bg(|| theme().accent))
                                                    .child(label(format!(
                                                        "{} ms",
                                                        t.start_ms.unwrap_or_default()
                                                    )))
                                                    .child(
                                                        text(name)
                                                            .flex_1()
                                                            .truncate()
                                                            .text_size(px(12.)),
                                                    )
                                                    .child(label(format!("{} ms", t.elapsed_ms))),
                                            );
                                        }
                                        list
                                    },
                                ));
                        }
                        let overlay_left = {
                            let (a, b) = drag.get().unwrap_or((0., 0.));
                            w.project(a.min(b)).clamp(0., 1.)
                        };
                        let overlay_width = {
                            let (a, b) = drag.get().unwrap_or((0., 0.));
                            ((a - b).abs() / w.span()).clamp(0.002, 1.)
                        };
                        rows = rows.child(
                            view()
                                .test_id("analysis.gantt")
                                .relative()
                                .w_full()
                                .on_layout(move |bounds: &Bounds<Points>| {
                                    let measured = bounds.size.width.0;
                                    if measured > 1.
                                        && (measured - width.get_untracked()).abs() > 0.5
                                    {
                                        width.set(measured);
                                    }
                                })
                                .on_mouse_move(move |e: &nsh_core::MouseEvent| {
                                    if e.pressed_button != Some(nsh_core::MouseButton::Left) {
                                        return;
                                    }
                                    let measured = width.get_untracked();
                                    let track = (measured - GANTT_LABEL_WIDTH).max(1.);
                                    let fraction = ((e.position.x.0 - GANTT_LABEL_WIDTH) / track)
                                        .clamp(0., 1.);
                                    if let Some((start, _)) = drag.get_untracked() {
                                        drag.set(Some((start, fraction)));
                                    } else {
                                        drag.set(Some((fraction, fraction)));
                                    }
                                })
                                .on_mouse_up(move |e: &nsh_core::MouseEvent| {
                                    let Some((a, b)) = drag.get_untracked() else {
                                        return;
                                    };
                                    drag.set(None);
                                    let measured = width.get_untracked();
                                    let track = (measured - GANTT_LABEL_WIDTH).max(1.);
                                    if (a - b).abs() * track > 6. {
                                        window.update(|current| {
                                            if e.modifiers.shift {
                                                *current = current.panned((a - b) * current.span());
                                            } else {
                                                *current = current.selected(a, b);
                                            }
                                        });
                                    }
                                })
                                .on_wheel(move |e: &nsh_core::WheelEvent| {
                                    let measured = width.get_untracked();
                                    let track = (measured - GANTT_LABEL_WIDTH).max(1.);
                                    let delta = e.delta.points(px(32.));
                                    if e.modifiers.ctrl || e.modifiers.cmd {
                                        if delta.y.0 == 0. {
                                            return;
                                        }
                                        let anchor = ((e.position.x.0 - GANTT_LABEL_WIDTH) / track)
                                            .clamp(0., 1.);
                                        let factor = if delta.y.0 < 0. { 0.8 } else { 1.25 };
                                        window.update(|current| {
                                            *current = current.zoomed(factor, anchor)
                                        });
                                    } else {
                                        let dx = if delta.x.0 != 0. {
                                            delta.x.0
                                        } else {
                                            delta.y.0
                                        };
                                        if dx != 0. {
                                            window.update(|current| {
                                                *current =
                                                    current.panned(dx / track * current.span())
                                            });
                                        }
                                    }
                                })
                                .child(chart_rows)
                                .child(when(
                                    move || drag.get().is_some(),
                                    move || {
                                        view()
                                            .absolute()
                                            .top(px(0.))
                                            .bottom(px(0.))
                                            .left(px(GANTT_LABEL_WIDTH))
                                            .right(px(0.))
                                            .child(
                                                view()
                                                    .absolute()
                                                    .top(px(0.))
                                                    .bottom(px(0.))
                                                    .left(relative(overlay_left))
                                                    .w(relative(overlay_width))
                                                    .rounded(px(2.))
                                                    .bg(|| theme().ring.opacity(0.16))
                                                    .border_1()
                                                    .border_color(|| theme().ring)
                                                    .pointer_events(PointerEvents::BoxNone),
                                            )
                                    },
                                )),
                        );
                    }
                    if let Some(index) = store.chosen_task()
                        && let Some(t) = report.tasks.get(index)
                    {
                        let (upstream, downstream) = report.task_links(index);
                        let mut details = column()
                            .w_full()
                            .gap_1()
                            .p_2()
                            .rounded(px(5.))
                            .border_1()
                            .border_color(|| theme().border)
                            .test_id("analysis.task-details");
                        let mut header = row()
                            .child(
                                text(task_name(t))
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(|| theme().foreground),
                            )
                            .child(
                                text(format!(
                                    "{} ms · {}",
                                    t.elapsed_ms,
                                    state_label(t.effective_status())
                                ))
                                .text_size(px(11.5))
                                .text_color(|| theme().muted_foreground),
                            );
                        if critical_set.contains(&index) {
                            header = header.child(
                                text(tr("analysis.critical_path"))
                                    .test_id("analysis.critical-badge")
                                    .text_size(px(11.))
                                    .text_color(crate::theme::warning),
                            );
                        }
                        details = details.child(header);
                        let mut meta_parts = Vec::new();
                        if let Some(start) = t.start_ms {
                            meta_parts.push(format!("{start} ms"));
                        }
                        if !t.thread.is_empty() {
                            meta_parts.push(t.thread.clone());
                        }
                        if let Some(plugin) = (!t.plugin.is_empty()).then_some(t.plugin.clone()) {
                            meta_parts.push(plugin);
                        } else if !t.category.is_empty() {
                            meta_parts.push(t.category.clone());
                        }
                        if !t.cache_miss_reason.is_empty() {
                            meta_parts.push(format!(
                                "{}: {}",
                                tr_string("analysis.reason")(),
                                t.cache_miss_reason
                            ));
                        }
                        if !meta_parts.is_empty() {
                            details = details.child(
                                text(meta_parts.join(" · "))
                                    .w_full()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(|| theme().muted_foreground),
                            );
                        }
                        for (label_key, ids, prefix) in [
                            ("analysis.upstream", upstream, "up"),
                            ("analysis.downstream", downstream, "down"),
                        ] {
                            let mut links = row().flex_wrap().items_center().gap_1();
                            links = links.child(
                                text(tr(label_key))
                                    .flex_shrink_0()
                                    .text_size(px(11.5))
                                    .text_color(|| theme().muted_foreground),
                            );
                            for id in ids {
                                let name = task_name(&report.tasks[id]);
                                links = links.child(
                                    button()
                                        .test_id(&format!("analysis.dep-{prefix}-{id}"))
                                        .h(px(22.))
                                        .px_1p5()
                                        .rounded(px(4.))
                                        .bg(|| theme().muted)
                                        .hover(|s| s.bg(|| theme().accent))
                                        .on_press(move || store.set_chosen_task(Some(id)))
                                        .child(
                                            text(name)
                                                .text_size(px(11.))
                                                .text_color(crate::theme::link),
                                        ),
                                );
                            }
                            details = details.child(links);
                        }
                        rows = rows.child(details);
                    }
                    let total = report
                        .tasks
                        .iter()
                        .filter(|t| !t.nested)
                        .map(|t| t.elapsed_ms as f64)
                        .sum::<f64>()
                        .max(1.);
                    rows = rows.child(
                        row()
                            .h(px(25.))
                            .border_b_1()
                            .border_color(|| theme().border)
                            .child(label(tr("analysis.rank"))),
                    );
                    let mut last = None;
                    for i in ranked(&report, &query, store.group()) {
                        let t = &report.tasks[i];
                        if !w.is_full()
                            && t.start_ms
                                .is_some_and(|start| !w.overlaps(start, t.elapsed_ms, span))
                        {
                            continue;
                        }
                        let on_critical = critical_set.contains(&i);
                        let key = match store.group() {
                            1 => Some(&t.module),
                            2 => Some(&t.category),
                            _ => None,
                        };
                        if key != last
                            && let Some(k) = key
                        {
                            rows = rows.child(label(if k.is_empty() {
                                nsh_core::t!("analysis.other")
                            } else {
                                k.clone()
                            }));
                            last = key;
                        }
                        let mut name = task_name(t);
                        if t.cached {
                            name.push_str(&format!("  · {}", nsh_core::t!("analysis.cached")));
                        }
                        if on_critical {
                            name.push_str(&format!(
                                "  · {}",
                                nsh_core::t!("analysis.critical_path")
                            ));
                        }
                        rows = rows.child(
                            button()
                                .test_id(&format!("analysis.task-{i}"))
                                .w_full()
                                .on_press(move || store.toggle_chosen_task(i))
                                .bg(move || {
                                    if store.chosen_task() == Some(i) {
                                        theme().ring.opacity(0.17)
                                    } else if on_critical {
                                        crate::theme::warning().opacity(0.08)
                                    } else {
                                        AdaptiveColor::TRANSPARENT
                                    }
                                })
                                .hover(|s| s.bg(|| theme().accent))
                                .tooltip(crate::controls::hint_tooltip(SharedString::from(
                                    name.clone(),
                                )))
                                .child(bar(name, t.elapsed_ms, t.elapsed_ms as f64 / total)),
                        );
                    }
                    rows.into_element()
                })),
        );
    let mut toolbar = row()
        .flex_wrap()
        .px_2()
        .py_1()
        .child(label(tr("analysis.log")));
    let levels = ["info", "debug", "warn", "error"];
    for (i, (key, test_id)) in [
        ("analysis.info", "analysis.log-info"),
        ("analysis.debug", "analysis.log-debug"),
        ("analysis.warn", "analysis.log-warn"),
        ("analysis.error", "analysis.log-error"),
    ]
    .into_iter()
    .enumerate()
    {
        toolbar = toolbar.child(
            scope_chip(
                tr(key),
                move || store.log_level() == i,
                move || store.set_log_level(i),
            )
            .test_id(test_id)
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring)),
        );
    }
    let toolbar = toolbar.child(view().flex_1()).child(
        text_field()
            .test_id("analysis.log-filter")
            .w(px(156.))
            .placeholder(tr_string("analysis.search"))
            .value(move || store.log_filter())
            .on_change(move |v: &str| {
                if v != store.log_filter() {
                    store.set_log_filter(v.to_owned());
                }
            }),
    );
    let logs = column().flex_1().child(toolbar).child(dynamic(move || {
        let report = data.get();
        let query = store.log_filter().to_lowercase();
        let allowed_logs = store
            .chosen_task()
            .filter(|&i| i < report.tasks.len())
            .map(|i| {
                report
                    .task_log_indices(i)
                    .into_iter()
                    .collect::<std::collections::HashSet<usize>>()
            });
        let current_level = levels[store.log_level().min(levels.len() - 1)];
        let lines = report
            .logs
            .iter()
            .enumerate()
            .filter(|(idx, (kind, line))| {
                analysis::effective_log_level(kind, line) == current_level
                    && line.to_lowercase().contains(&query)
                    && allowed_logs
                        .as_ref()
                        .is_none_or(|allowed| allowed.contains(idx))
            })
            .map(|(_, (_, line))| line.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        nsh_base::editor()
            .test_id("analysis.log-editor")
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .line_numbers(false)
            .read_only(true)
            .value(Some(SharedString::from(lines)))
            .fixed_code_typography(12., 20.)
            .into_element()
    }));
    nsh_base::v_resizable()
        .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
        .child(resizable_panel().min_size(px(64.)).child(top))
        .child(
            resizable_panel()
                .min_size(px(52.))
                .size(Some(px(99.)))
                .child(logs),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn sample() -> BuildAnalysis {
        BuildAnalysis {
            name: "assembleHap".into(),
            elapsed_ms: 100,
            outcome: BuildOutcome::Succeeded,
            tasks: vec![
                BuildTaskTiming {
                    task: "SignHap".into(),
                    elapsed_ms: 20,
                    ..Default::default()
                },
                BuildTaskTiming {
                    task: "CompileArkTS".into(),
                    elapsed_ms: 90,
                    ..Default::default()
                },
                BuildTaskTiming {
                    task: "CompileArkTS".into(),
                    elapsed_ms: 70,
                    nested: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn timings_sort_and_filter_without_counting_workers_twice() {
        let r = sample();
        assert_eq!(ranked(&r, "", 0), vec![1, 0]);
        assert_eq!(ranked(&r, "compile", 0), vec![1]);
    }

    fn trace_sample() -> BuildAnalysis {
        BuildAnalysis {
            name: "assembleHap".into(),
            finished: "2026-01-02 | 10:20".into(),
            command: "hvigorw assembleHap --mode module".into(),
            elapsed_ms: 1000,
            outcome: BuildOutcome::Succeeded,
            daemon_memory_mb: Some(1800),
            daemon_memory_limit_mb: Some(2048),
            tasks: vec![
                BuildTaskTiming {
                    module: "lib".into(),
                    task: "PreBuild".into(),
                    category: "Build".into(),
                    plugin: "Build".into(),
                    elapsed_ms: 50,
                    start_ms: Some(0),
                    thread: "Main Thread".into(),
                    state: BuildTaskStatus::UpToDate,
                    cached: true,
                    ..Default::default()
                },
                BuildTaskTiming {
                    module: "lib".into(),
                    task: "CompileArkTS".into(),
                    category: "Compile".into(),
                    plugin: "ArkTS".into(),
                    elapsed_ms: 300,
                    start_ms: Some(50),
                    thread: "Main Thread".into(),
                    state: BuildTaskStatus::Executed,
                    cache_miss_reason: "source changed".into(),
                    always_run: true,
                    ..Default::default()
                },
                BuildTaskTiming {
                    module: "entry".into(),
                    task: "CompileArkTS".into(),
                    category: "Compile".into(),
                    plugin: "ArkTS".into(),
                    elapsed_ms: 400,
                    start_ms: Some(350),
                    thread: "Main Thread".into(),
                    state: BuildTaskStatus::Executed,
                    dependencies: vec!["lib:CompileArkTS".into()],
                    cache_miss_reason: "source changed".into(),
                    ..Default::default()
                },
                BuildTaskTiming {
                    module: "entry".into(),
                    task: "PackageHap".into(),
                    category: "Package".into(),
                    plugin: "Hvigor".into(),
                    elapsed_ms: 100,
                    start_ms: Some(750),
                    thread: "Main Thread".into(),
                    state: BuildTaskStatus::FromCache,
                    cached: true,
                    dependencies: vec!["entry:CompileArkTS".into()],
                    ..Default::default()
                },
                BuildTaskTiming {
                    module: "entry".into(),
                    task: "SignHap".into(),
                    category: "Sign".into(),
                    plugin: "Hvigor".into(),
                    elapsed_ms: 50,
                    start_ms: Some(850),
                    thread: "Main Thread".into(),
                    state: BuildTaskStatus::Executed,
                    dependencies: vec!["entry:PackageHap".into()],
                    ..Default::default()
                },
            ],
            logs: vec![
                ("warn".into(), "slow node detected in entry".into()),
                ("info".into(), "build finished".into()),
            ],
            ..Default::default()
        }
    }

    #[component]
    fn TraceHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        detail(Arc::new(trace_sample()), signal(true), computed(Vec::new))
    }

    #[component]
    fn CompareHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let old = Arc::new(BuildAnalysis {
            name: "previous".into(),
            finished: "2026-01-02 | 10:15".into(),
            elapsed_ms: 1200,
            outcome: BuildOutcome::Succeeded,
            tasks: vec![
                BuildTaskTiming {
                    module: "entry".into(),
                    task: "CompileArkTS".into(),
                    elapsed_ms: 900,
                    start_ms: Some(0),
                    ..Default::default()
                },
                BuildTaskTiming {
                    module: "entry".into(),
                    task: "PackageHap".into(),
                    elapsed_ms: 300,
                    start_ms: Some(900),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        let new = Arc::new(trace_sample());
        let all = computed({
            let old = old.clone();
            let new = new.clone();
            move || vec![old.clone(), new.clone()]
        });
        detail(new, signal(true), all)
    }

    #[component]
    fn BuildHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        detail(Arc::new(sample()), signal(true), computed(Vec::new))
    }

    #[component]
    fn AnalyzerHistory() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let items = signal(Vec::new());
        let model = Model {
            disk: items,
            imported: signal(Vec::new()),
            index: signal(0),
            error: signal(String::new()),
            busy: signal(false),
        };
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .test_id("seed-history")
                    .child(text("Seed"))
                    .on_press(move || {
                        let mut report = sample();
                        report.name = "entry/long-module-name/".repeat(12);
                        report.command = "assembleHap --debug".repeat(18);
                        items.set(vec![Arc::new(report)]);
                    }),
            )
            .child(analyzer(model))
    }

    #[test]
    fn empty_analyzer_has_no_inert_choice_and_narrow_history_opens_the_selected_build()
    -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<AnalyzerHistory>());
        config.viewport = nsh_engine::Size::new(px(960.), px(510.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("No History")?;
        assert_eq!(app.screen().count("text:Overview")?, 0);
        app.set_viewport(nsh_engine::Size::new(px(315.), px(510.)))?;
        for target in ["id:analysis.refresh", "id:analysis.import"] {
            let layout = app.screen().layout(target)?.unwrap();
            assert!(!layout.clipped && layout.bounds.right() <= px(315.));
        }
        app.press("id:seed-history")?;
        app.press("id:analysis.history-entry")?;
        app.wait_for("Total build duration")?;
        app.press("Tasks")?;
        app.wait_for("id:analysis.task-filter")?;
        let filter = app.screen().layout("id:analysis.task-filter")?.unwrap();
        assert!(!filter.clipped && filter.bounds.right() <= px(315.));
        app.press("id:toggle-build-history")?;
        app.press("id:analysis.history-entry")?;
        app.wait_for("id:toggle-build-history")
    }

    #[test]
    fn navigate_overview_and_tasks() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<BuildHarness>());
        cfg.viewport = nsh_engine::Size::new(px(980.), px(420.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("Total build duration")?;
        ui.press("Tasks")?;
        ui.wait_for("No Grouping")?;
        ui.wait_for("id:analysis.task-1")?;
        ui.press("Warn")?;
        Ok(())
    }

    #[test]
    fn gantt_zooms_pans_and_navigates_task_dependencies() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TraceHarness>());
        cfg.viewport = nsh_engine::Size::new(px(1180.), px(720.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("Total build duration")?;
        ui.press("Tasks")?;
        ui.wait_for("id:analysis.gantt")?;
        ui.wait_for("id:analysis.gantt-task-2")?;
        ui.wait_for("id:analysis.task-0")?;
        ui.press("id:analysis.gantt-zoom-in")?;
        ui.wait_for("125 ms – 875 ms (75%)")?;
        ui.wait_for_gone("id:analysis.task-0", Duration::from_secs(1))?;
        ui.press("id:analysis.gantt-pan-right")?;
        ui.wait_for("250 ms – 1000 ms (75%)")?;
        ui.press("id:analysis.gantt-reset")?;
        ui.wait_for("0 ms – 1000 ms")?;
        ui.press("id:analysis.gantt-task-2")?;
        ui.wait_for("id:analysis.task-details")?;
        ui.wait_for("id:analysis.dep-up-1")?;
        ui.wait_for("id:analysis.dep-down-3")?;
        ui.press("id:analysis.dep-up-1")?;
        ui.wait_for("id:analysis.dep-down-2")?;
        ui.wait_for("id:analysis.critical-badge")?;
        Ok(())
    }

    #[test]
    fn insights_and_plugins_views_show_cache_memory_and_shares() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TraceHarness>());
        cfg.viewport = nsh_engine::Size::new(px(1120.), px(720.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("Total build duration")?;
        ui.press("id:analysis.mode")?;
        ui.wait_for("Optimization Insights")?;
        ui.press("Optimization Insights")?;
        ui.wait_for("id:analysis.insights")?;
        ui.wait_for("id:analysis.insight-0")?;
        ui.wait_for("Cache Miss")?;
        ui.wait_for("Hvigor Daemon Memory Pressure")?;
        ui.wait_for("id:analysis.warning-0")?;
        ui.press("id:analysis.mode")?;
        ui.wait_for("Plugins")?;
        ui.press("Plugins")?;
        ui.wait_for("id:analysis.plugins")?;
        ui.wait_for("id:analysis.plugin-0")?;
        ui.wait_for("id:analysis.treemap")?;
        Ok(())
    }

    #[test]
    fn compare_view_shows_deltas_between_history_entries() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<CompareHarness>());
        cfg.viewport = nsh_engine::Size::new(px(1120.), px(720.));
        let mut ui = nsh_testing::Headless::start(cfg).unwrap();
        ui.wait_for("Total build duration")?;
        ui.press("id:analysis.mode")?;
        ui.wait_for("Compare Builds")?;
        ui.press("Compare Builds")?;
        ui.wait_for("id:analysis.compare")?;
        ui.wait_for("id:analysis.compare-baseline")?;
        ui.wait_for("id:analysis.compare-row-0")?;
        ui.wait_for("1200 ms → 1000 ms (-200 ms)")?;
        Ok(())
    }

    #[test]
    fn treemap_layout_tiles_the_full_area() {
        let items = vec![
            BuildPluginShare {
                name: "ArkTS".into(),
                elapsed_ms: 700,
                tasks: 2,
                share: 0.7,
            },
            BuildPluginShare {
                name: "Hvigor".into(),
                elapsed_ms: 300,
                tasks: 2,
                share: 0.3,
            },
        ];
        let rects = treemap_layout(&items, 400., 200.);
        assert_eq!(rects.len(), 2);
        let area: f32 = rects.iter().map(|r| r.w * r.h).sum();
        assert!((area - 80000.).abs() < 1.);
        let big = rects.iter().find(|r| r.index == 0).unwrap();
        assert!((big.w * big.h) > 50000.);
    }

    #[component]
    fn OutcomeHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let imported = signal(vec![Arc::new(BuildAnalysis {
            name: "timing-trace".into(),
            elapsed_ms: 1,
            outcome: BuildOutcome::Unknown,
            tasks: vec![BuildTaskTiming {
                task: "compile".into(),
                elapsed_ms: 1,
                start_ms: Some(0),
                ..Default::default()
            }],
            ..Default::default()
        })]);
        let disk = signal(vec![
            Arc::new(BuildAnalysis {
                name: "hvigor-pass".into(),
                finished: "2026-01-02 | 10:20".into(),
                elapsed_ms: 900,
                outcome: BuildOutcome::Succeeded,
                tasks: vec![BuildTaskTiming {
                    module: "entry".into(),
                    task: "PackageHap".into(),
                    elapsed_ms: 900,
                    start_ms: Some(0),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            Arc::new(BuildAnalysis {
                name: "hvigor-fail".into(),
                finished: "2026-01-02 | 10:15".into(),
                elapsed_ms: 400,
                outcome: BuildOutcome::Failed,
                tasks: vec![BuildTaskTiming {
                    module: "entry".into(),
                    task: "SignHap".into(),
                    elapsed_ms: 400,
                    state: BuildTaskStatus::Failed,
                    start_ms: Some(0),
                    ..Default::default()
                }],
                ..Default::default()
            }),
        ]);
        analyzer(Model {
            disk,
            imported,
            index: signal(0),
            error: signal(String::new()),
            busy: signal(false),
        })
    }

    #[test]
    fn outcome_indicators_distinguish_timing_only_traces_from_explicit_results()
    -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<OutcomeHarness>());
        cfg.viewport = nsh_engine::Size::new(px(980.), px(460.));
        let mut app = nsh_testing::Headless::start(cfg).unwrap();

        app.wait_for("Timing only · 1 ms")?;
        app.wait_for("2026-01-02 | 10:20 · Succeeded")?;
        app.wait_for("2026-01-02 | 10:15 · Failed")?;
        app.wait_for("id:analysis.history-status-0-unknown")?;
        app.wait_for("id:analysis.history-status-1-succeeded")?;
        app.wait_for("id:analysis.history-status-2-failed")?;
        assert_eq!(
            app.screen()
                .count("id:analysis.history-status-0-succeeded")?,
            0
        );
        app.wait_for("id:analysis.detail-status-unknown")?;
        assert_eq!(
            app.screen().count("id:analysis.detail-status-succeeded")?,
            0
        );
        assert_eq!(app.screen().count("id:analysis.detail-status-failed")?, 0);
        assert_eq!(
            app.screen()
                .accessibility(Some("id:analysis.detail-status-unknown"))?
                .and_then(|node| node.label),
            Some("Timing data only; build outcome not recorded".to_owned())
        );

        app.press("hvigor-pass")?;
        app.wait_for("id:analysis.detail-status-succeeded")?;
        assert_eq!(app.screen().count("id:analysis.detail-status-unknown")?, 0);
        assert_eq!(
            app.screen()
                .accessibility(Some("id:analysis.detail-status-succeeded"))?
                .and_then(|node| node.label),
            Some("Build succeeded".to_owned())
        );

        app.press("hvigor-fail")?;
        app.wait_for("id:analysis.detail-status-failed")?;
        assert_eq!(
            app.screen()
                .accessibility(Some("id:analysis.detail-status-failed"))?
                .and_then(|node| node.label),
            Some("Build failed".to_owned())
        );

        app.press("timing-trace")?;
        app.wait_for("id:analysis.detail-status-unknown")?;
        let badge = app
            .screen()
            .layout("id:analysis.detail-status-unknown")?
            .unwrap();
        assert!(!badge.clipped && badge.bounds.right() <= px(980.));
        Ok(())
    }

    fn artifact_gate_harness(appearance: Appearance) -> impl IntoElement {
        use open_deveco_core::{BuildArtifact, BuildReport, BuildTarget, arkui_x::ArkUiXTarget};

        crate::theme::apply_ide_theme();
        nsh_core::element::set_color_scheme(appearance);
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);

        let root = std::env::temp_dir().join("open-deveco-analyzer-ui-test");
        let artifact_button = |id: &'static str, file: &'static str, target: BuildTarget| {
            let path = root.join(file);
            button().test_id(id).child(text(file)).on_press(move || {
                analysis::record_for_test(&BuildReport {
                    success: true,
                    elapsed_ms: 42,
                    artifact: Some(BuildArtifact {
                        target,
                        output_path: path.clone(),
                        signed: false,
                    }),
                    ..Default::default()
                });
            })
        };

        let model = Model {
            disk: signal(Vec::new()),
            imported: signal(Vec::new()),
            index: signal(0),
            error: signal(String::new()),
            busy: signal(false),
        };
        let unsupported_path = root.join("app-debug.apk");

        view()
            .size_full()
            .flex_col()
            .child(
                row()
                    .flex_wrap()
                    .child(artifact_button(
                        "seed.apk",
                        "app-debug.apk",
                        BuildTarget::ArkUiX(ArkUiXTarget::AndroidApk),
                    ))
                    .child(artifact_button(
                        "seed.aab",
                        "app-release.aab",
                        BuildTarget::ArkUiX(ArkUiXTarget::AndroidAab),
                    ))
                    .child(artifact_button(
                        "seed.framework",
                        "ArkUI.framework",
                        BuildTarget::ArkUiX(ArkUiXTarget::IosFramework),
                    ))
                    .child(artifact_button("seed.hap", "entry.hap", BuildTarget::Hap))
                    .child(artifact_button("seed.hsp", "shared.hsp", BuildTarget::Hsp))
                    .child(artifact_button("seed.har", "lib.har", BuildTarget::Har))
                    .child(artifact_button("seed.app", "bundle.app", BuildTarget::App))
                    .child(
                        button()
                            .test_id("trigger-unsupported-direct")
                            .child(text("Direct APK"))
                            .on_press(move || analysis::open_package(unsupported_path.clone())),
                    )
                    .child(actions()),
            )
            .child(text(|| {
                let active = store::ai::active_file_name().unwrap_or_default();
                format!("active={active}")
            }))
            .child(text(|| format!("status={}", store::status_message())))
            .child(view().flex_1().min_h(px(0.)).child(analyzer(model)))
    }

    #[component]
    fn ArtifactGateLightHarness() -> impl IntoElement {
        artifact_gate_harness(Appearance::Light)
    }

    #[component]
    fn ArtifactGateDarkHarness() -> impl IntoElement {
        artifact_gate_harness(Appearance::Dark)
    }

    fn check_artifact_gating(mut app: nsh_testing::Headless) -> Result<(), String> {
        app.wait_for("No History")?;
        assert_eq!(app.screen().count("id:build-artifact-open")?, 0);

        for (seed_id, file_name) in [
            ("id:seed.apk", "app-debug.apk"),
            ("id:seed.aab", "app-release.aab"),
            ("id:seed.framework", "ArkUI.framework"),
        ] {
            app.press(seed_id)?;
            app.wait_for("id:build-artifact-open")?;
            app.wait_for("id:analysis.artifact-open")?;
            assert!(
                !app.screen().enabled("id:build-artifact-open")?,
                "toolbar action must be disabled for {file_name}"
            );
            assert!(
                !app.screen().enabled("id:analysis.artifact-open")?,
                "analyzer detail action must be disabled for {file_name}"
            );
            assert!(
                !app.screen()
                    .layout("id:build-artifact-open")?
                    .unwrap()
                    .clipped
            );
            assert!(
                !app.screen()
                    .layout("id:analysis.artifact-open")?
                    .unwrap()
                    .clipped
            );
        }

        // Direct open_package on unsupported artifact surfaces status feedback without opening a file.
        app.press("id:trigger-unsupported-direct")?;
        app.wait_for(
            "status=Analyze HAP/APP supports .hap, .hsp, .har, .app, and .hqf packages (.apk is unsupported).",
        )?;
        app.wait_for("active=")?;

        for (seed_id, button_id, file_name) in [
            ("id:seed.hap", "id:build-artifact-open", "entry.hap"),
            ("id:seed.hsp", "id:analysis.artifact-open", "shared.hsp"),
            ("id:seed.har", "id:build-artifact-open", "lib.har"),
            ("id:seed.app", "id:analysis.artifact-open", "bundle.app"),
        ] {
            app.press(seed_id)?;
            app.wait_for("id:build-artifact-open")?;
            app.wait_for("id:analysis.artifact-open")?;
            assert!(
                app.screen().enabled("id:build-artifact-open")?,
                "toolbar action must be enabled for {file_name}"
            );
            assert!(
                app.screen().enabled("id:analysis.artifact-open")?,
                "analyzer detail action must be enabled for {file_name}"
            );
            app.press(button_id)?;
            app.wait_for(&format!("active={file_name}"))?;
        }
        Ok(())
    }

    #[test]
    fn unsupported_and_supported_artifacts_gate_both_analyzer_actions_in_light_theme()
    -> Result<(), String> {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ArtifactGateLightHarness>());
        cfg.viewport = nsh_engine::Size::new(px(1080.), px(640.));
        let app = nsh_testing::Headless::start(cfg).unwrap();
        check_artifact_gating(app)
    }

    #[test]
    fn artifact_gating_stays_accessible_and_unclipped_in_dark_theme() -> Result<(), String> {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ArtifactGateDarkHarness>());
        cfg.viewport = nsh_engine::Size::new(px(1080.), px(640.));
        let app = nsh_testing::Headless::start(cfg).unwrap();
        check_artifact_gating(app)
    }

    fn log_classification_harness(appearance: Appearance) -> impl IntoElement {
        crate::theme::apply_ide_theme();
        nsh_core::element::set_color_scheme(appearance);
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);

        let model = Model {
            disk: signal(Vec::new()),
            imported: signal(Vec::new()),
            index: signal(0),
            error: signal(String::new()),
            busy: signal(false),
        };
        let seed_report = button()
            .test_id("seed-log-report")
            .child(text("Seed Logs"))
            .on_press(|| {
                analysis::record_for_test(&open_deveco_core::BuildReport {
                    success: true,
                    elapsed_ms: 88,
                    task_timings: vec![BuildTaskTiming {
                        task: "CompileArkTS".into(),
                        elapsed_ms: 88,
                        ..Default::default()
                    }],
                    logs: vec![
                        "output: build/debug/demo.hap".into(),
                        "0 errors, 0 warnings".into(),
                        "Compiling src/pages/warning_dialog.ets".into(),
                        "[DEBUG] Daemon pool ready".into(),
                        "[WARN] Deprecated API in Index.ets".into(),
                        "> hvigor ERROR: CompileArkTS failed on error_code.ts".into(),
                    ],
                    ..Default::default()
                });
            });

        view()
            .size_full()
            .flex_col()
            .child(row().child(seed_report))
            .child(view().flex_1().min_h(px(0.)).child(analyzer(model)))
    }

    #[component]
    fn LogClassificationLightHarness() -> impl IntoElement {
        log_classification_harness(Appearance::Light)
    }

    #[component]
    fn LogClassificationDarkHarness() -> impl IntoElement {
        log_classification_harness(Appearance::Dark)
    }

    fn check_log_classification_ui(mut app: nsh_testing::Headless) -> Result<(), String> {
        app.wait_for("No History")?;
        app.press("id:seed-log-report")?;
        app.wait_for("Total build duration")?;

        // Switch to Tasks mode and verify level chips stay accurate without false positives.
        app.press("Tasks")?;
        app.wait_for("id:analysis.log-info")?;

        for chip in [
            "id:analysis.log-info",
            "id:analysis.log-debug",
            "id:analysis.log-warn",
            "id:analysis.log-error",
        ] {
            let layout = app.screen().layout(chip)?.unwrap();
            assert!(!layout.clipped, "chip {chip} must not be clipped");
        }

        // Info is active initially and must keep paths, zero summaries, and warning_dialog.ets.
        app.wait_for("text:output: build/debug/demo.hap")?;
        app.wait_for("text:0 errors, 0 warnings")?;
        app.wait_for("text:Compiling src/pages/warning_dialog.ets")?;
        assert_eq!(app.screen().count("text:[DEBUG] Daemon pool ready")?, 0);
        assert_eq!(
            app.screen()
                .count("text:[WARN] Deprecated API in Index.ets")?,
            0
        );
        assert_eq!(
            app.screen()
                .count("text:> hvigor ERROR: CompileArkTS failed on error_code.ts")?,
            0
        );

        app.press("id:analysis.log-debug")?;
        app.wait_for("text:[DEBUG] Daemon pool ready")?;
        assert_eq!(app.screen().count("text:output: build/debug/demo.hap")?, 0);

        app.press("id:analysis.log-warn")?;
        app.wait_for("text:[WARN] Deprecated API in Index.ets")?;
        assert_eq!(app.screen().count("text:0 errors, 0 warnings")?, 0);
        assert_eq!(
            app.screen()
                .count("text:Compiling src/pages/warning_dialog.ets")?,
            0
        );

        app.press("id:analysis.log-error")?;
        app.wait_for("text:> hvigor ERROR: CompileArkTS failed on error_code.ts")?;
        assert_eq!(app.screen().count("text:0 errors, 0 warnings")?, 0);

        // Switch to Insights and check Warnings excludes info paths/zero summaries.
        app.press("id:analysis.mode")?;
        app.wait_for("Optimization Insights")?;
        app.press("Optimization Insights")?;
        app.wait_for("id:analysis.insights")?;
        app.wait_for("id:analysis.warning-0")?;
        app.wait_for("id:analysis.warning-1")?;
        assert_eq!(app.screen().count("id:analysis.warning-2")?, 0);
        app.wait_for("text:[WARN] Deprecated API in Index.ets")?;
        app.wait_for("text:> hvigor ERROR: CompileArkTS failed on error_code.ts")?;
        assert_eq!(app.screen().count("text:output: build/debug/demo.hap")?, 0);
        assert_eq!(app.screen().count("text:0 errors, 0 warnings")?, 0);
        Ok(())
    }

    #[test]
    fn analyzer_logs_and_warnings_exclude_paths_and_zero_summaries_in_light_theme()
    -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            LogClassificationLightHarness,
        >());
        cfg.viewport = nsh_engine::Size::new(px(1080.), px(720.));
        let app = nsh_testing::Headless::start(cfg).unwrap();
        check_log_classification_ui(app)
    }

    #[test]
    fn analyzer_logs_and_warnings_exclude_paths_and_zero_summaries_in_dark_theme()
    -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            LogClassificationDarkHarness,
        >());
        cfg.viewport = nsh_engine::Size::new(px(1080.), px(720.));
        let app = nsh_testing::Headless::start(cfg).unwrap();
        check_log_classification_ui(app)
    }

    struct SessionRestoreServices(open_deveco_core::AppServices);
    impl Drop for SessionRestoreServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    struct TraceSessionBuildStub;

    impl open_deveco_core::BuildService for TraceSessionBuildStub {
        fn name(&self) -> &'static str {
            "analyzer-trace-session-stub"
        }
        fn sync_project(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn build(
            &self,
            _: &std::path::Path,
            _: open_deveco_core::BuildTarget,
            _: bool,
        ) -> open_deveco_core::CoreResult<open_deveco_core::BuildArtifact> {
            Err(open_deveco_core::CoreError::NotImplemented("build"))
        }
        fn build_history(
            &self,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<BuildAnalysis>> {
            Ok(Vec::new())
        }
        fn analyze_trace(
            &self,
            path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<BuildAnalysis> {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("trace")
                .to_owned();
            if stem == "trace-a" {
                Ok(BuildAnalysis {
                    name: "Imported Trace A".into(),
                    finished: "2026-01-01 | 09:00".into(),
                    elapsed_ms: 320,
                    outcome: BuildOutcome::Succeeded,
                    tasks: vec![BuildTaskTiming {
                        module: "entry".into(),
                        task: "CompileTraceA".into(),
                        elapsed_ms: 320,
                        start_ms: Some(0),
                        thread: "Main Thread".into(),
                        ..Default::default()
                    }],
                    logs: vec![("warn".into(), "Warn from Trace A".into())],
                    ..Default::default()
                })
            } else {
                Ok(BuildAnalysis {
                    name: "Imported Trace B".into(),
                    finished: "2026-01-01 | 09:05".into(),
                    elapsed_ms: 510,
                    outcome: BuildOutcome::Failed,
                    tasks: vec![BuildTaskTiming {
                        module: "lib".into(),
                        task: "CompileTraceB".into(),
                        elapsed_ms: 510,
                        start_ms: Some(0),
                        thread: "Main Thread".into(),
                        ..Default::default()
                    }],
                    logs: vec![("error".into(), "Error from Trace B".into())],
                    ..Default::default()
                })
            }
        }
    }

    static TRACE_ROOT_A: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    static TRACE_ROOT_B: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

    #[component]
    fn TraceSessionTabsHarness() -> impl IntoElement {
        let root_a = TRACE_ROOT_A.get().unwrap().clone();
        let root_b = TRACE_ROOT_B.get().unwrap().clone();
        untracked(|| {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            analysis::hide(true);
            analysis::set_project_root_for_test(root_a);
            analysis::seed_build_and_sync_tabs_for_test();
            analysis::show();
        });
        view()
            .size_full()
            .flex_col()
            .child(
                row()
                    .child(
                        button()
                            .test_id("switch-project-b")
                            .child(text("Switch Project B"))
                            .on_press(move || analysis::set_project_root_for_test(root_b.clone())),
                    )
                    .child(
                        button()
                            .test_id("reopen-analyzer")
                            .child(text("Reopen Analyzer"))
                            .on_press(analysis::show),
                    ),
            )
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(crate::panels::build_logs::logs_panel()),
            )
    }

    fn run_trace_session_persistence_check(
        scheme: nsh_core::platform::ColorScheme,
        trace_a: &std::path::Path,
        trace_b: &std::path::Path,
    ) -> Result<(), String> {
        let gone = Duration::from_secs(2);
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TraceSessionTabsHarness>());
        cfg.viewport = nsh_engine::Size::new(px(1120.), px(720.));
        cfg.environment.color_scheme = scheme;
        let mut app = nsh_testing::Headless::start(cfg).unwrap();

        let wait_import_ready = |app: &mut nsh_testing::Headless| -> Result<(), String> {
            app.wait_until("analysis.import ready", Duration::from_secs(5), |s| {
                s.enabled("id:analysis.import").unwrap_or(false)
            })
        };

        app.wait_for("id:build-analysis")?;
        wait_import_ready(&mut app)?;

        // Import 2 external trace files outside .hvigor/report.
        app.on_pick_paths(vec![trace_a.to_path_buf()])?;
        app.press("id:analysis.import")?;
        app.wait_for("id:analysis.detail-head >> Imported Trace A")?;
        wait_import_ready(&mut app)?;

        app.on_pick_paths(vec![trace_b.to_path_buf()])?;
        app.press("id:analysis.import")?;
        app.wait_for("id:analysis.detail-head >> Imported Trace B")?;

        // Select first imported report (`Imported Trace A`), switch to `Tasks`, and select its task.
        app.press("text:Imported Trace A")?;
        app.wait_for("id:analysis.detail-head >> Imported Trace A")?;
        app.press("Tasks")?;
        app.wait_for("id:analysis.task-0")?;
        app.press("id:analysis.task-0")?;
        app.wait_for("id:analysis.task-details >> text:entry:CompileTraceA")?;

        // Switch to Build Output and Sync Output without closing Build Analyzer.
        app.press("id:build-tab-analysis.output")?;
        app.wait_for_gone("id:build-analysis", gone)?;
        app.press("id:build-tab-toolbar.sync")?;
        app.wait_for_gone("id:build-analysis", gone)?;

        // Return to Build Analyzer and confirm both imported reports, active selection, mode, and task remain.
        app.press("id:build-tab-analysis.build")?;
        app.wait_for("id:build-analysis")?;
        app.wait_for("text:Imported Trace B")?;
        app.wait_for("id:analysis.detail-head >> Imported Trace A")?;
        app.wait_for("id:analysis.task-details >> text:entry:CompileTraceA")?;

        // Closing the Build Analyzer tab explicitly clears imported reports and selection.
        app.press("id:close-analysis.build")?;
        app.wait_for_gone("id:build-analysis", gone)?;
        app.press("id:reopen-analyzer")?;
        app.wait_for("id:build-analysis")?;
        wait_import_ready(&mut app)?;
        assert_eq!(app.screen().count("text:Imported Trace A")?, 0);
        assert_eq!(app.screen().count("text:Imported Trace B")?, 0);

        // Import in Project A, switch project to Project B, and verify old imported reports disappear.
        app.on_pick_paths(vec![trace_a.to_path_buf()])?;
        app.press("id:analysis.import")?;
        app.wait_for("id:analysis.detail-head >> Imported Trace A")?;
        app.press("id:switch-project-b")?;
        app.wait_for_gone("id:build-analysis", gone)?;
        app.press("id:reopen-analyzer")?;
        app.wait_for("id:build-analysis")?;
        wait_import_ready(&mut app)?;
        assert_eq!(app.screen().count("text:Imported Trace A")?, 0);
        Ok(())
    }

    #[test]
    fn imported_reports_and_selection_survive_output_tab_switches_until_close_or_project_change_across_themes()
    -> Result<(), String> {
        let base = std::env::temp_dir().join("open-deveco-analyzer-tab-session");
        let _ = std::fs::remove_dir_all(&base);
        let root_a = base.join("project-a");
        let root_b = base.join("project-b");
        let external = base.join("external");
        std::fs::create_dir_all(&root_a).unwrap();
        std::fs::create_dir_all(&root_b).unwrap();
        std::fs::create_dir_all(&external).unwrap();
        let trace_a = external.join("trace-a.json");
        let trace_b = external.join("trace-b.json");
        std::fs::write(&trace_a, "{}").unwrap();
        std::fs::write(&trace_b, "{}").unwrap();

        let _ = TRACE_ROOT_A.set(root_a.clone());
        let _ = TRACE_ROOT_B.set(root_b.clone());

        let original = crate::services::app_services();
        let _restore = SessionRestoreServices(original.clone());
        crate::services::set_app_services(open_deveco_core::AppServices {
            build: std::sync::Arc::new(TraceSessionBuildStub),
            ..original
        });

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            run_trace_session_persistence_check(scheme, &trace_a, &trace_b)?;
        }

        let _ = std::fs::remove_dir_all(&base);
        Ok(())
    }

    fn task_log_filter_harness(appearance: Appearance) -> impl IntoElement {
        crate::theme::apply_ide_theme();
        nsh_core::element::set_color_scheme(appearance);
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);

        let arkdown_report = Arc::new(BuildAnalysis {
            name: "arkdown-demo".into(),
            elapsed_ms: 1520,
            outcome: BuildOutcome::Succeeded,
            tasks: vec![
                BuildTaskTiming {
                    module: "demo".into(),
                    task: "Preparing project".into(),
                    elapsed_ms: 370,
                    start_ms: Some(0),
                    log_indices: vec![0, 1],
                    ..Default::default()
                },
                BuildTaskTiming {
                    module: "demo".into(),
                    task: "Bundling".into(),
                    elapsed_ms: 1150,
                    start_ms: Some(370),
                    log_indices: vec![2, 3, 4],
                    ..Default::default()
                },
                BuildTaskTiming {
                    module: "demo".into(),
                    task: "Packaging".into(),
                    elapsed_ms: 10,
                    start_ms: Some(1510),
                    log_indices: vec![5],
                    ..Default::default()
                },
            ],
            logs: vec![
                ("info".into(), "[1/3] Preparing project...".into()),
                ("info".into(), "✓ [1/3] Preparing project (370ms)".into()),
                ("info".into(), "[2/3] Bundling...".into()),
                (
                    "warn".into(),
                    "[arkdown:warn] Deprecated asset in demo bundle".into(),
                ),
                ("info".into(), "✓ [2/3] Bundling (1.15s)".into()),
                ("info".into(), "✓ [3/3] Packaging (10ms)".into()),
                ("info".into(), "✓ built in 1.52s".into()),
            ],
            ..Default::default()
        });

        let multi_module_report = Arc::new(BuildAnalysis {
            name: "multi-module-build".into(),
            elapsed_ms: 2430,
            outcome: BuildOutcome::Succeeded,
            tasks: vec![
                BuildTaskTiming {
                    module: "entry".into(),
                    task: "Bundling".into(),
                    elapsed_ms: 820,
                    start_ms: Some(0),
                    log_indices: vec![1],
                    ..Default::default()
                },
                BuildTaskTiming {
                    module: "feature".into(),
                    task: "Bundling".into(),
                    elapsed_ms: 410,
                    start_ms: Some(820),
                    log_indices: vec![3],
                    ..Default::default()
                },
                BuildTaskTiming {
                    module: "entry".into(),
                    task: "default@CompileArkTS".into(),
                    elapsed_ms: 900,
                    start_ms: Some(1230),
                    log_indices: vec![4, 5],
                    ..Default::default()
                },
                BuildTaskTiming {
                    module: "feature".into(),
                    task: "default@CompileArkTS".into(),
                    elapsed_ms: 300,
                    start_ms: Some(2130),
                    log_indices: vec![6, 7],
                    ..Default::default()
                },
            ],
            logs: vec![
                ("info".into(), "✓ [1/2] Preparing project (100ms)".into()),
                ("info".into(), "✓ [2/2] Bundling (820ms)".into()),
                ("info".into(), "✓ [1/2] Preparing feature (50ms)".into()),
                ("info".into(), "✓ [2/2] Bundling (410ms)".into()),
                (
                    "info".into(),
                    "> hvigor INFO: Starting :entry:default@CompileArkTS...".into(),
                ),
                (
                    "info".into(),
                    "> hvigor Finished :entry:default@CompileArkTS... after 900 ms".into(),
                ),
                (
                    "info".into(),
                    "> hvigor INFO: Starting :feature:default@CompileArkTS...".into(),
                ),
                (
                    "info".into(),
                    "> hvigor Finished :feature:default@CompileArkTS... after 300 ms".into(),
                ),
            ],
            ..Default::default()
        });

        let legacy_report = Arc::new(BuildAnalysis {
            name: "legacy-unattributed".into(),
            elapsed_ms: 1520,
            outcome: BuildOutcome::Succeeded,
            tasks: vec![
                BuildTaskTiming {
                    module: "demo".into(),
                    task: "Preparing project".into(),
                    elapsed_ms: 370,
                    start_ms: Some(0),
                    ..Default::default()
                },
                BuildTaskTiming {
                    module: "demo".into(),
                    task: "Bundling".into(),
                    elapsed_ms: 1150,
                    start_ms: Some(370),
                    ..Default::default()
                },
            ],
            logs: vec![
                ("info".into(), "[1/3] Preparing project...".into()),
                ("info".into(), "✓ [1/3] Preparing project (370ms)".into()),
                ("info".into(), "✓ [2/3] Bundling (1.15s)".into()),
            ],
            ..Default::default()
        });

        let model = Model {
            disk: signal(Vec::new()),
            imported: signal(vec![arkdown_report, multi_module_report, legacy_report]),
            index: signal(0),
            error: signal(String::new()),
            busy: signal(false),
        };
        analyzer(model)
    }

    #[component]
    fn TaskLogFilterLightHarness() -> impl IntoElement {
        task_log_filter_harness(Appearance::Light)
    }

    #[component]
    fn TaskLogFilterDarkHarness() -> impl IntoElement {
        task_log_filter_harness(Appearance::Dark)
    }

    fn check_task_log_filter_ui(mut app: nsh_testing::Headless) -> Result<(), String> {
        app.wait_for("Total build duration")?;
        app.press("Tasks")?;
        app.wait_for("id:analysis.task-1")?;

        // All Info logs appear before any task is chosen, including Arkdown Bundling stage line.
        app.wait_for("text:✓ [1/3] Preparing project (370ms)")?;
        app.wait_for("text:✓ [2/3] Bundling (1.15s)")?;
        app.wait_for("text:✓ built in 1.52s")?;

        // Select demo:Bundling -> keeps Bundling stage logs visible and hides unrelated stages/summary.
        app.press("id:analysis.task-1")?;
        app.wait_for("text:✓ [2/3] Bundling (1.15s)")?;
        app.wait_for("text:[2/3] Bundling...")?;
        assert_eq!(
            app.screen()
                .count("text:✓ [1/3] Preparing project (370ms)")?,
            0
        );
        assert_eq!(app.screen().count("text:✓ built in 1.52s")?, 0);

        // Combine chosen task with Warn level chip.
        app.press("id:analysis.log-warn")?;
        app.wait_for("text:[arkdown:warn] Deprecated asset in demo bundle")?;
        assert_eq!(app.screen().count("text:✓ [2/3] Bundling (1.15s)")?, 0);

        // Switch back to Info and narrow further with keyword filter.
        app.press("id:analysis.log-info")?;
        app.wait_for("text:[2/3] Bundling...")?;
        app.type_text("id:analysis.log-filter", "1.15s")?;
        app.wait_for("text:✓ [2/3] Bundling (1.15s)")?;
        assert_eq!(app.screen().count("text:[2/3] Bundling...")?, 0);

        // Clear keyword and deselect demo:Bundling -> all Info logs return.
        app.clear("id:analysis.log-filter")?;
        app.wait_for("text:[2/3] Bundling...")?;
        app.press("id:analysis.task-1")?;
        app.wait_for("text:✓ [1/3] Preparing project (370ms)")?;
        app.wait_for("text:✓ built in 1.52s")?;

        // Multi-module report isolates same-named Arkdown & Hvigor tasks per module.
        app.press("text:multi-module-build")?;
        app.wait_for("id:analysis.detail-head >> multi-module-build")?;
        app.wait_for("id:analysis.task-0")?;
        app.press("id:analysis.task-0")?;
        app.wait_for("text:✓ [2/2] Bundling (820ms)")?;
        assert_eq!(app.screen().count("text:✓ [2/2] Bundling (410ms)")?, 0);

        app.press("id:analysis.task-1")?;
        app.wait_for("text:✓ [2/2] Bundling (410ms)")?;
        assert_eq!(app.screen().count("text:✓ [2/2] Bundling (820ms)")?, 0);

        app.press("id:analysis.task-2")?;
        app.wait_for("text:> hvigor Finished :entry:default@CompileArkTS... after 900 ms")?;
        assert_eq!(
            app.screen()
                .count("text:> hvigor Finished :feature:default@CompileArkTS... after 300 ms")?,
            0
        );

        // Legacy/imported report without log_indices falls back cleanly for Arkdown Bundling.
        app.press("text:legacy-unattributed")?;
        app.wait_for("id:analysis.detail-head >> legacy-unattributed")?;
        app.wait_for("id:analysis.task-1")?;
        app.press("id:analysis.task-1")?;
        app.wait_for("text:✓ [2/3] Bundling (1.15s)")?;
        assert_eq!(
            app.screen()
                .count("text:✓ [1/3] Preparing project (370ms)")?,
            0
        );
        Ok(())
    }

    #[test]
    fn task_selection_filters_arkdown_stage_and_multi_module_logs_in_light_theme()
    -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            TaskLogFilterLightHarness,
        >());
        cfg.viewport = nsh_engine::Size::new(px(1120.), px(720.));
        let app = nsh_testing::Headless::start(cfg).unwrap();
        check_task_log_filter_ui(app)
    }

    #[test]
    fn task_selection_filters_arkdown_stage_and_multi_module_logs_in_dark_theme()
    -> Result<(), String> {
        let mut cfg =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TaskLogFilterDarkHarness>());
        cfg.viewport = nsh_engine::Size::new(px(1120.), px(720.));
        let app = nsh_testing::Headless::start(cfg).unwrap();
        check_task_log_filter_ui(app)
    }
}
