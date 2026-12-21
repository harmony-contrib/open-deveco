//! Build History, Overview and Tasks share the Build tool window.
use crate::{
    controls::{
        button, icon_button, icon_menu_check_action, lucide_icon, popup_menu, scope_chip,
        text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store::{self, analysis},
};
use nsh_base::{h_resizable, resizable_panel, theme};
use nsh_core::{
    file_dialog::{FileFilter, OpenDialog},
    prelude::*,
};
use open_deveco_core::{BuildAnalysis, BuildTaskTiming};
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
            },
        ))
}

#[derive(Clone, Copy)]
struct Model {
    disk: Signal<Vec<Arc<BuildAnalysis>>>,
    imported: Signal<Vec<Arc<BuildAnalysis>>>,
    index: Signal<usize>,
    error: Signal<String>,
    busy: Signal<bool>,
}
impl Model {
    fn load(self, import: bool) {
        let root = store::current_project_root();
        let build = app_services().build;
        self.error.set(String::new());
        self.busy.set(true);
        spawn(async move {
            let path = if import {
                let dialog = OpenDialog::files()
                    .title(nsh_core::t!("analysis.import"))
                    .filter(FileFilter::new("JSON", ["json"]));
                match pick_paths(dialog).await {
                    Ok(Some(paths)) => paths.into_iter().next(),
                    Ok(None) => {
                        self.busy.set(false);
                        return;
                    }
                    Err(e) => {
                        self.error.set(e.to_string());
                        self.busy.set(false);
                        return;
                    }
                }
            } else {
                None
            };
            let result = blocking(move || match path {
                Some(p) => build.analyze_trace(&p).map(|r| vec![r]),
                None => build.build_history(&root),
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r.map_err(|e| e.to_string()));
            self.busy.set(false);
            match result {
                Ok(data) => {
                    let items = data.into_iter().map(Arc::new);
                    if import {
                        self.imported.update(|v| {
                            v.splice(0..0, items);
                            v.truncate(20);
                        });
                    } else {
                        self.disk.set(items.collect());
                    }
                    self.index.set(0);
                }
                Err(e) => self.error.set(e),
            }
        });
    }
}

fn status(success: bool) -> impl IntoElement {
    lucide_icon(
        if success {
            Lucide::Check
        } else {
            Lucide::CircleX
        },
        15.,
        move || {
            color(if success {
                crate::icons::Tone::Success.color()
            } else {
                theme().destructive
            })
        },
    )
}
pub(super) fn panel() -> impl IntoElement {
    let model = Model {
        disk: signal(vec![]),
        imported: signal(vec![]),
        index: signal(0),
        error: signal(String::new()),
        busy: signal(false),
    };
    model.load(false);
    analyzer(model)
}

fn analyzer(model: Model) -> impl IntoElement {
    let history = signal(true);
    let narrow = signal(false);
    let all = computed(move || {
        let mut history = model.imported.get();
        history.extend(analysis::history());
        history.extend(model.disk.get());
        history
    });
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
                        move || model.load(true),
                    )
                    .test_id("analysis.import")
                    .disabled(move || model.busy.get()),
                )
                .child(
                    icon_button(
                        Lucide::RefreshCw,
                        tr("explorer.refresh"),
                        || false,
                        move || model.load(false),
                    )
                    .test_id("analysis.refresh")
                    .disabled(move || model.busy.get()),
                ),
        )
        .child(when(
            move || narrow.get() && model.error.with(|e| !e.is_empty()),
            move || super::error_banner(move || model.error.get().into()),
        ))
        .child(when(
            move || narrow.get() && model.busy.get(),
            || label(tr("analysis.loading")),
        ))
        .child(when(
            move || all.with(|v| v.is_empty()) && !model.busy.get(),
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
                        let selected = move || model.index.get() == index;
                        let title = if r.finished.is_empty() {
                            format!("{} ms", r.elapsed_ms)
                        } else {
                            r.finished.clone()
                        };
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
                                model.index.set(index);
                                if narrow.get_untracked() {
                                    history.set(false);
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
                            .child(status(r.success))
                    },
                ))),
        );
    let right = column()
        .flex_1()
        .child(when(
            move || !narrow.get() && model.error.with(|e| !e.is_empty()),
            move || super::error_banner(move || model.error.get().into()),
        ))
        .child(dynamic(move || {
            let Some(report) = all.with(|v| v.get(model.index.get()).cloned()) else {
                return if model.busy.get() {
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
            detail(report, history).into_element()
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
                        .visible(move || history.get() || all.with(|v| v.is_empty()))
                        .size(Some(px(258.)))
                        .min_size(px(173.))
                        .child(left),
                )
                .child(
                    resizable_panel()
                        .visible(move || {
                            !narrow.get() || (!history.get() && !all.with(Vec::is_empty))
                        })
                        .min_size(px(175.))
                        .child(right),
                ),
        )
}

fn choices(options: &'static [&'static str], selected: Signal<usize>) -> impl IntoElement {
    let mut menu = popup_menu().trigger(
        view()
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
            .child(label(move || tr(options[selected.get()])()))
            .child(lucide_icon(Lucide::ChevronDown, 14., || {
                color(theme().muted_foreground)
            })),
    );
    for (i, &key) in options.iter().enumerate() {
        menu = menu.child(icon_menu_check_action(
            move || selected.get() == i,
            tr(key),
            move || selected.set(i),
        ));
    }
    menu
}

fn detail(report: Arc<BuildAnalysis>, history: Signal<bool>) -> impl IntoElement {
    let mode = signal(0usize);
    let group = signal(0usize);
    let query = signal(String::new());
    let data = signal(report.clone());
    let mut head = row()
        .flex_wrap()
        .px_2()
        .py_1()
        .border_b_1()
        .border_color(|| theme().border)
        .child(dynamic(move || {
            let icon = if history.get() {
                Lucide::ChevronLeft
            } else {
                Lucide::ChevronRight
            };
            icon_button(
                icon,
                tr("analysis.history"),
                || false,
                move || history.update(|v| *v = !*v),
            )
            .test_id("toggle-build-history")
            .into_element()
        }))
        .child(
            text(report.name.clone())
                .max_w(relative(0.8))
                .truncate()
                .tooltip(crate::controls::hint_tooltip(SharedString::from(
                    report.name.clone(),
                )))
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().foreground),
        )
        .child(
            text(report.finished.clone())
                .max_w(relative(0.85))
                .truncate()
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(status(report.success))
        .child(choices(&["analysis.overview", "analysis.tasks"], mode))
        .child(when(
            move || mode.get() == 1,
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
                        group,
                    ))
                    .child(
                        text_field()
                            .test_id("analysis.task-filter")
                            .w(px(132.))
                            .placeholder(tr_string("analysis.search"))
                            .value(move || query.get())
                            .on_change(move |s: &str| query.set(s.to_owned())),
                    )
            },
        ));
    if let Some(path) = report.artifact.clone() {
        head = head.child(icon_button(
            Lucide::Package,
            tr("analysis.package"),
            || false,
            move || analysis::open_package(path.clone()),
        ));
    }
    column()
        .flex_1()
        .child(head)
        .child(when(
            move || mode.get() == 0,
            move || overview(data.get_untracked(), mode),
        ))
        .child(when(
            move || mode.get() == 1,
            move || tasks(data, group, query),
        ))
}

fn overview(report: Arc<BuildAnalysis>, mode: Signal<usize>) -> impl IntoElement {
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
    let mut body = column().p_3().gap_2().child(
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
                            .on_press(move || mode.set(1))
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
            .child(
                (!report.command.is_empty() || !report.versions.is_empty())
                    .then(|| meta.flex_1().min_w(px(150.))),
            ),
    );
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

fn tasks(
    data: Signal<Arc<BuildAnalysis>>,
    group: Signal<usize>,
    query: Signal<String>,
) -> impl IntoElement {
    let chosen = signal(None::<usize>);
    effect(move || {
        let _ = query.get();
        chosen.set(None);
    });
    let top = column()
        .flex_1()
        .child(
            scroll()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(dynamic(move || {
                    let report = data.get();
                    let query = query.get().to_lowercase();
                    let mut rows = column().px_2().gap_1();
                    let mut threads = BTreeMap::new();
                    let mut span = report.elapsed_ms.max(1);
                    for (i, t) in report.tasks.iter().enumerate() {
                        if let Some(start) = t.start_ms
                            && task_name(t).to_lowercase().contains(&query)
                        {
                            threads
                                .entry(t.thread.clone())
                                .or_insert_with(Vec::new)
                                .push((i, t, start));
                            span = span.max(start.saturating_add(t.elapsed_ms));
                        }
                    }
                    if !threads.is_empty() {
                        let mut ruler = view().flex_row().flex_1().justify_between();
                        for i in 0..=4 {
                            ruler = ruler.child(
                                text(format!("{} ms", span.saturating_mul(i) / 4))
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(|| theme().foreground),
                            );
                        }
                        rows = rows.child(
                            row()
                                .h(px(24.))
                                .child(
                                    text(tr("analysis.timeline"))
                                        .w(px(115.))
                                        .max_w(relative(0.35))
                                        .truncate()
                                        .text_size(px(12.)),
                                )
                                .child(ruler),
                        );
                    }
                    for (thread, items) in threads {
                        let expanded = signal(false);
                        let details = items.iter().map(|(i, _, _)| *i).collect::<Vec<_>>();
                        let mut track = view()
                            .relative()
                            .flex_1()
                            .h(px(24.))
                            .overflow_hidden()
                            .bg(|| theme().muted);
                        for (i, t, start) in items {
                            let name = task_name(t);
                            let cached = t.cached;
                            let hint = format!("{name}   {} ms", t.elapsed_ms);
                            track = track.child(
                                button()
                                    .absolute()
                                    .left(relative(start as f32 / span as f32))
                                    .top(px(2.))
                                    .h(px(20.))
                                    .rounded(px(3.))
                                    .w(relative(t.elapsed_ms as f32 / span as f32))
                                    .min_w(px(2.))
                                    .overflow_hidden()
                                    .bg(move || {
                                        if chosen.get() == Some(i) {
                                            theme().ring.opacity(0.55)
                                        } else if cached {
                                            theme().muted_foreground.opacity(0.28)
                                        } else {
                                            theme().ring.opacity(0.24)
                                        }
                                    })
                                    .hover(|s| s.opacity(0.82))
                                    .on_press(move || {
                                        chosen.update(|current| {
                                            *current = (*current != Some(i)).then_some(i)
                                        })
                                    })
                                    .tooltip(crate::controls::hint_tooltip(SharedString::from(
                                        hint,
                                    )))
                                    .child(
                                        text(name)
                                            .text_size(px(11.))
                                            .truncate()
                                            .text_color(|| theme().foreground),
                                    ),
                            );
                        }
                        rows = rows
                            .child(
                                row()
                                    .child(
                                        button()
                                            .w(px(115.))
                                            .max_w(relative(0.35))
                                            .h(px(24.))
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
                                                text(thread).flex_1().text_size(px(12.)).truncate(),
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
                                                    s.outline(px(2.)).outline_color(|| theme().ring)
                                                })
                                                .on_press(move || {
                                                    chosen.update(|v| {
                                                        *v = (*v != Some(i)).then_some(i)
                                                    })
                                                })
                                                .bg(move || {
                                                    if chosen.get() == Some(i) {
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
                                                    text(task_name(t))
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
                    for i in ranked(&report, &query, group.get()) {
                        let t = &report.tasks[i];
                        let key = match group.get() {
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
                        rows = rows.child(
                            button()
                                .w_full()
                                .on_press(move || {
                                    chosen.update(|current| {
                                        *current = (*current != Some(i)).then_some(i)
                                    })
                                })
                                .bg(move || {
                                    if chosen.get() == Some(i) {
                                        theme().ring.opacity(0.17)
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
    let level = signal(0usize);
    let filter = signal(String::new());
    let mut toolbar = row()
        .flex_wrap()
        .px_2()
        .py_1()
        .child(label(tr("analysis.log")));
    let levels = ["info", "debug", "warn", "error"];
    for (i, key) in [
        "analysis.info",
        "analysis.debug",
        "analysis.warn",
        "analysis.error",
    ]
    .into_iter()
    .enumerate()
    {
        toolbar = toolbar.child(scope_chip(
            tr(key),
            move || level.get() == i,
            move || level.set(i),
        ));
    }
    let toolbar = toolbar.child(view().flex_1()).child(
        text_field()
            .w(px(156.))
            .placeholder(tr_string("analysis.search"))
            .value(move || filter.get())
            .on_change(move |v: &str| filter.set(v.to_owned())),
    );
    let logs = column().flex_1().child(toolbar).child(dynamic(move || {
        let report = data.get();
        let query = filter.get().to_lowercase();
        let target = chosen.get().map(|i| task_name(&report.tasks[i]));
        let lines = report
            .logs
            .iter()
            .filter(|(kind, line)| {
                kind == levels[level.get()]
                    && line.to_lowercase().contains(&query)
                    && target.as_ref().is_none_or(|name| line.contains(name))
            })
            .map(|(_, line)| line.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        nsh_base::editor()
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .line_numbers(false)
            .read_only(true)
            .value(Some(SharedString::from(lines)))
            .font_size(px(12.))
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

    fn sample() -> BuildAnalysis {
        BuildAnalysis {
            name: "assembleHap".into(),
            elapsed_ms: 100,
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

    #[component]
    fn BuildHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        detail(Arc::new(sample()), signal(true))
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
        ui.wait_for("CompileArkTS")?;
        ui.press("Warn")?;
        Ok(())
    }
}
