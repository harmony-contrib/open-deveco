//! File and project diagnostics use the same filter and navigation controls.
use crate::{
    controls::{icon_button, lucide_icon, semantic_icon, text_field},
    i18n::{tr, tr_string},
    icons::{Lucide, diagnostic_icon, file_icon_for_path},
    store::{
        self,
        inspection::{self, report},
    },
};
use nsh_base::{button, theme};
use nsh_core::prelude::*;
use open_deveco_core::{Diagnostic, DiagnosticSeverity as Severity};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

fn row() -> View {
    view().flex_row().items_center().min_w(px(0.)).gap_1()
}

#[derive(Clone, Default, PartialEq)]
struct Filter {
    rule: String,
    severity: Option<Severity>,
    collapsed: BTreeSet<PathBuf>,
}
impl Filter {
    fn accepts(&self, d: &Diagnostic) -> bool {
        let level = match self.severity {
            Some(Severity::Information) => {
                matches!(d.severity, Severity::Information | Severity::Hint)
            }
            Some(level) => level == d.severity,
            None => true,
        };
        level
            && (self.rule.is_empty()
                || d.code.as_ref().is_some_and(|code| {
                    code.to_lowercase()
                        .contains(&self.rule.trim().to_lowercase())
                }))
    }
}

fn scope(project: bool, key: &'static str) -> impl IntoElement {
    let selected = move || report().with(|r| r.workspace == project);
    button()
        .h(px(26.))
        .px_2()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .style_when(selected, |s| s.bg(|| theme().accent))
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move || {
            if project {
                inspection::show_workspace()
            } else {
                inspection::show_current()
            }
        })
        .child(
            text(tr(key))
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
        .test_id(key)
}

fn severity_filter(level: Severity, filter: Signal<Filter>) -> impl IntoElement {
    let (icon, key) = diagnostic_icon(level);
    let selected = move || filter.with(|f| f.severity == Some(level));
    button()
        .flex_row()
        .items_center()
        .gap_1()
        .px_1p5()
        .h(px(25.))
        .rounded(px(4.))
        .test_id(key)
        .tooltip(nsh_base::tooltip().child(text(tr(key))))
        .hover(|s| s.bg(|| theme().accent))
        .style_when(selected, |s| s.bg(|| theme().accent))
        .on_press(move || {
            filter.update(|f| {
                f.severity = if f.severity == Some(level) {
                    None
                } else {
                    Some(level)
                }
            })
        })
        .child(semantic_icon(icon, 14.))
        .child(
            text(move || {
                inspection::rows()
                    .iter()
                    .filter(|d| {
                        d.severity == level
                            || (level == Severity::Information && d.severity == Severity::Hint)
                    })
                    .count()
                    .to_string()
            })
            .text_size(px(11.5))
            .text_color(|| theme().foreground),
        )
}

fn toolbar(filter: Signal<Filter>) -> View {
    let busy = || report().with(|r| r.busy);
    super::panel_toolbar()
        .child(
            row()
                .child(super::panel_title(store::BottomTab::Problems))
                .child(scope(false, "inspection.current"))
                .child(scope(true, "inspection.project"))
                .child(
                    icon_button(
                        Lucide::Play,
                        tr("inspection.inspect"),
                        || false,
                        inspection::start,
                    )
                    .disabled(busy)
                    .test_id("inspection.run"),
                )
                .child(when(busy, || {
                    icon_button(
                        Lucide::Square,
                        tr("inspection.stop"),
                        || false,
                        inspection::stop,
                    )
                }))
                .child(
                    icon_button(
                        Lucide::Wrench,
                        tr("inspection.fix"),
                        || false,
                        inspection::fix_current,
                    )
                    .disabled(|| {
                        !store::active_file_snapshot().is_some_and(|(p, _)| inspection::fixable(&p))
                    })
                    .test_id("inspection.fix"),
                )
                .child(when(
                    || report().with(|s| s.workspace),
                    move || {
                        icon_button(
                            Lucide::ListChecks,
                            tr("inspection.fix_project"),
                            || false,
                            inspection::fix_project,
                        )
                        .disabled(move || busy() || inspection::rows().is_empty())
                        .test_id("inspection.fix_project")
                    },
                ))
                .child(when(store::can_undo_plugin_workspace_edit, || {
                    icon_button(
                        Lucide::Undo2,
                        tr("inspection.undo"),
                        || false,
                        || {
                            if store::undo_plugin_workspace_edit() {
                                store::set_status_custom(
                                    nsh_core::t!("inspection.undone").to_string(),
                                );
                            }
                        },
                    )
                    .test_id("inspection.undo")
                }))
                .child(
                    icon_button(
                        Lucide::Download,
                        tr("inspection.export"),
                        || false,
                        inspection::export,
                    )
                    .disabled(move || busy() || inspection::rows().is_empty())
                    .test_id("inspection.export"),
                ),
        )
        .child(
            row()
                .child(severity_filter(Severity::Error, filter))
                .child(severity_filter(Severity::Warning, filter))
                .child(severity_filter(Severity::Information, filter))
                .child(
                    text_field()
                        .w(px(165.))
                        .h(px(26.))
                        .placeholder(tr_string("inspection.filter"))
                        .value(move || filter.with(|f| f.rule.clone()))
                        .on_change(move |s: &str| filter.update(|f| f.rule = s.to_owned()))
                        .test_id("inspection.filter"),
                )
                .child(when(
                    move || filter.with(|f| !f.rule.is_empty() || f.severity.is_some()),
                    move || {
                        icon_button(
                            Lucide::X,
                            tr("inspection.clear"),
                            || false,
                            move || filter.set(Filter::default()),
                        )
                        .test_id("inspection.clear")
                    },
                ))
                .child(super::hide_tool()),
        )
}

fn issue(d: &Diagnostic) -> impl IntoElement {
    let (icon, sev) = diagnostic_icon(d.severity);
    let file = d.file.clone();
    let (line, col) = (d.line, d.column);
    let diagnostic = d.clone();
    let message = crate::i18n::diagnostic_message(d);
    let quick_file = file.clone();
    let quick_range = d.range.filter(|_| {
        matches!(
            d.code.as_deref(),
            Some(
                "@i18n/translation-not-provided"
                    | "@i18n/redundant-translation"
                    | "@i18n/quantity-translation"
            )
        )
    });
    let code = d.code.clone().unwrap_or_default();
    button()
        .w_full()
        .min_w(px(0.))
        .h(px(25.))
        .pl(px(38.))
        .pr_3()
        .flex_row()
        .items_center()
        .gap_2()
        .test_id("inspection.problem")
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move || store::open_diagnostic_location(file.clone(), line, col))
        .child(
            view()
                .accessible(true)
                .label(tr(sev))
                .child(semantic_icon(icon, 14.)),
        )
        .child(
            text(message.clone())
                .text_size(px(12.))
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_color(|| theme().foreground),
        )
        .child(
            text(code.clone())
                .text_size(px(11.))
                .max_w(px(240.))
                .truncate()
                .text_color(|| theme().muted_foreground),
        )
        .child(
            text(format!("{line}:{col}"))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(when(
            move || quick_range.is_some(),
            move || {
                let file = quick_file.clone();
                icon_button(
                    Lucide::Lightbulb,
                    tr("resource_checks.quick"),
                    || false,
                    move || {
                        store::open_diagnostic_location(file.clone(), line, col);
                        if let Some(range) = quick_range
                            && store::active_file_snapshot().is_some_and(|(path, _)| path == file)
                        {
                            store::request_code_actions(range);
                        }
                    },
                )
                .test_id("resource-check.quick")
            },
        ))
        .child(
            icon_button(
                Lucide::Sparkles,
                tr("ai.fix"),
                || false,
                move || {
                    store::open_diagnostic_location(
                        diagnostic.file.clone(),
                        diagnostic.line,
                        diagnostic.column,
                    );
                    store::ai::prepare(open_deveco_core::ai::Task::Fix, Some(diagnostic.clone()));
                },
            )
            .test_id("assistant-fix-problem"),
        )
        .tooltip(nsh_base::tooltip().child(text(format!("{message}  {code}"))))
}

fn file_header(path: PathBuf, n: usize, closed: bool, filter: Signal<Filter>) -> View {
    let root = store::current_project_root();
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let dir = path
        .strip_prefix(&root)
        .unwrap_or(&path)
        .parent()
        .unwrap_or(std::path::Path::new(""))
        .display()
        .to_string();
    let icon = file_icon_for_path(&name, None);
    let target = path.clone();
    let mut header = row().h(px(27.)).w_full().px_2().child(
        button()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .flex_row()
            .gap_1p5()
            .items_center()
            .test_id("inspection.group")
            .hover(|s| s.bg(|| theme().accent))
            .on_press(move || {
                filter.update(|f| {
                    if !f.collapsed.remove(&target) {
                        f.collapsed.insert(target.clone());
                    }
                })
            })
            .child(lucide_icon(
                if closed {
                    Lucide::ChevronRight
                } else {
                    Lucide::ChevronDown
                },
                13.,
                || color(theme().muted_foreground),
            ))
            .child(semantic_icon(icon, 15.))
            .child(
                text(name)
                    .text_size(px(12.5))
                    .text_color(|| theme().foreground),
            )
            .child(
                text(n.to_string())
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground),
            )
            .child(
                text(dir)
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground),
            ),
    );
    if inspection::fixable(&path) {
        header = header.child(
            icon_button(
                Lucide::Wrench,
                tr("inspection.fix_file"),
                || false,
                move || inspection::fix_file(&path),
            )
            .test_id("inspection.fix_file"),
        );
    }
    header
}

fn list(filter: Signal<Filter>) -> View {
    let all = inspection::rows();
    let filter_state = filter.get();
    let mut groups = BTreeMap::new();
    for item in all.iter().filter(|d| filter_state.accepts(d)) {
        groups.entry(&item.file).or_insert_with(Vec::new).push(item);
    }
    let mut content = view().w_full().flex_col().py_1();
    if let Some(message) = report().with(|s| {
        if !s.workspace {
            None
        } else if s.busy {
            Some(nsh_core::t!("inspection.running").to_string())
        } else {
            s.error.clone()
        }
    }) {
        content = content.child(
            text(message)
                .px_3()
                .py_1()
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
        if groups.is_empty() {
            return content;
        }
    }
    if groups.is_empty() {
        let key = if all.is_empty() {
            "panels.problems_empty"
        } else {
            "inspection.empty"
        };
        return content.child(
            text(tr(key))
                .px_3()
                .py_2()
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    for (path, items) in groups {
        let closed = filter_state.collapsed.contains(path);
        content = content.child(file_header(path.clone(), items.len(), closed, filter));
        if !closed {
            for item in items {
                content = content.child(issue(item));
            }
        }
    }
    content
}

pub fn problems_panel() -> impl IntoElement {
    let filter = signal(Filter::default());
    view()
        .size_full()
        .min_h(px(0.))
        .flex_col()
        .child(toolbar(filter))
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(dynamic(move || list(filter))),
        )
}
