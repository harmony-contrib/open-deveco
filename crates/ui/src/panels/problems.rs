//! File and project diagnostics use the same filter and navigation controls.
pub(crate) mod linter;
use super::console::{copy, selection::Selection};
use crate::{
    controls::{
        FloatingMenuItem, button, icon_button, lucide_icon, primary_button, secondary_button,
        semantic_icon, show_floating_context_menu, text_field,
    },
    i18n::{tr, tr_string},
    icons::{Lucide, diagnostic_icon, file_icon_for_path},
    store::{
        self,
        inspection::{self, report},
    },
};
use nsh_base::theme;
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
fn matches_text(d: &Diagnostic, mut matches: impl FnMut(&str) -> bool) -> bool {
    d.code.as_deref().is_some_and(&mut matches)
        || matches(&d.message)
        || (d
            .code
            .as_deref()
            .is_some_and(|code| code.starts_with("@i18n/"))
            && matches(&crate::i18n::diagnostic_message(d)))
}

impl Filter {
    fn clear(&mut self) {
        self.rule.clear();
        self.severity = None;
    }

    fn accepts(&self, d: &Diagnostic) -> bool {
        let level = match self.severity {
            Some(Severity::Information) => {
                matches!(d.severity, Severity::Information | Severity::Hint)
            }
            Some(level) => level == d.severity,
            None => true,
        };
        let query = self.rule.trim().to_lowercase();
        level && (query.is_empty() || matches_text(d, |s| s.to_lowercase().contains(&query)))
    }
}

fn scope(project: bool, key: &'static str) -> impl IntoElement {
    let selected = move || report().with(|r| r.workspace == project);
    button()
        .h(px(26.))
        .px_2()
        .items_center()
        .justify_center()
        .selected(selected)
        .style_when(selected, |s| {
            s.border_b_1().border_color(|| theme().primary)
        })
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
        .cursor_pointer()
        .tooltip(crate::controls::hint_tooltip(tr(key)))
        .hover(|s| s.bg(|| theme().accent))
        .selected(selected)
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
                        Lucide::CodeXml,
                        tr("inspection.linter"),
                        || false,
                        inspection::linter::full,
                    )
                    .tooltip(crate::controls::hint_tooltip(tr("inspection.linter")))
                    .test_id("inspection.linter"),
                )
                .child(
                    crate::controls::command_button(
                        Lucide::Play,
                        "inspection.inspect",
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
                    crate::controls::command_button(
                        Lucide::Wrench,
                        "inspection.fix",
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
                .child(when(
                    || report().with(|s| s.workspace && !s.unused.is_empty()),
                    move || {
                        let targets = computed(move || {
                            let active = filter.get();
                            inspection::rows()
                                .iter()
                                .filter(|d| active.accepts(d))
                                .filter_map(inspection::unused_entry)
                                .collect::<Vec<_>>()
                        });
                        icon_button(
                            Lucide::Eraser,
                            tr("inspection.remove_all"),
                            || false,
                            move || inspection::prepare_cleanup(targets.get_untracked()),
                        )
                        .disabled(move || {
                            report().with(|s| s.busy || s.cleaning) || targets.with(Vec::is_empty)
                        })
                        .test_id("inspection.remove_all")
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
                            move || filter.update(Filter::clear),
                        )
                        .test_id("inspection.clear")
                    },
                ))
                .child(super::hide_tool()),
        )
}

fn issue(
    d: &Diagnostic,
    item: nsh_base::ButtonElement,
    inspect: bool,
    selection: Selection,
) -> impl IntoElement {
    let (icon, sev) = diagnostic_icon(d.severity);
    let file = d.file.clone();
    let (line, col) = (d.line, d.column);
    let diagnostic = d.clone();
    let message = crate::i18n::diagnostic_message(d);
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
    let mut line_view = row().w_full();
    if !inspect && let Some(entry) = inspection::unused_entry(d) {
        line_view = line_view.child(
            icon_button(
                Lucide::Trash,
                tr("inspection.remove_unused"),
                || false,
                move || inspection::prepare_cleanup(vec![entry.clone()]),
            )
            .disabled(|| report().with(|s| s.busy || s.cleaning))
            .test_id("inspection.remove_unused"),
        );
    } else if !inspect && let Some(range) = quick_range {
        let path = file.clone();
        line_view = line_view.child(
            icon_button(
                Lucide::Lightbulb,
                tr("resource_checks.quick"),
                || false,
                move || {
                    store::open_diagnostic_location(path.clone(), line, col);
                    if store::active_file_snapshot().is_some_and(|(p, _)| p == path) {
                        store::request_code_actions(range)
                    }
                },
            )
            .test_id("resource-check.quick"),
        );
    } else if !inspect && code.starts_with("clang-tidy") {
        let path = file.clone();
        let range = d.range.unwrap_or_else(|| {
            let at = open_deveco_core::TextPosition {
                line: d.line.saturating_sub(1),
                column: d.column.saturating_sub(1),
            };
            open_deveco_core::TextRange { start: at, end: at }
        });
        line_view = line_view.child(
            icon_button(
                Lucide::Lightbulb,
                tr("cpp.clang_tidy_fix"),
                || false,
                move || {
                    store::open_diagnostic_location(path.clone(), line, col);
                    if store::active_file_snapshot().is_some_and(|(p, _)| p == path) {
                        store::request_code_actions(range)
                    }
                },
            )
            .test_id("inspection.clang_tidy_fix"),
        );
    } else if !inspect
        && matches!(
            code.as_str(),
            "ohos-permission-reason" | "ohos-permission-scene"
        )
        && let Some(range) = d.range
    {
        let path = file.clone();
        line_view = line_view.child(
            icon_button(
                Lucide::Lightbulb,
                tr("inspection.permission"),
                || false,
                move || {
                    store::open_diagnostic_location(path.clone(), line, col);
                    if store::active_file_snapshot().is_some_and(|(p, _)| p == path) {
                        store::request_code_actions(range)
                    }
                },
            )
            .test_id("inspection.permission"),
        );
    } else {
        line_view = line_view.child(view().w(px(30.)));
    }
    let menu_diagnostic = diagnostic.clone();
    let selected = inspect.then(|| stored(diagnostic.clone()));
    let item = if let Some(row) = selected {
        let active =
            move || inspection::linter::selection().with(|s| row.with(|d| s.0.as_ref() == Some(d)));
        item.selected(active)
            .style_when(active, |s| s.bg(|| theme().sidebar_accent))
    } else {
        item
    };
    let row_el = line_view
        .child(
            item.flex_1()
                .min_w(px(0.))
                .h(px(25.))
                .pl(px(4.))
                .pr_3()
                .flex_row()
                .items_center()
                .gap_2()
                .test_id("inspection.problem")
                .hover(|s| s.bg(|| theme().accent))
                .on_press(move || {
                    if let Some(row) = selected {
                        inspection::linter::selection()
                            .set(inspection::linter::Selection(Some(row.with(|d| d.clone()))));
                    }
                    store::open_diagnostic_location(file.clone(), line, col)
                })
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
                .tooltip(crate::controls::hint_tooltip(SharedString::from(format!(
                    "{message}  {code}"
                )))),
        )
        .child(
            icon_button(
                Lucide::Sparkles,
                tr("ai.fix_action"),
                || false,
                move || {
                    store::ai::fix(diagnostic.clone());
                },
            )
            .test_id("assistant-fix-problem"),
        );
    row_el.on_context_menu(move |event: &ContextMenuEvent| {
        let open_file = menu_diagnostic.file.clone();
        let copy_file = open_file.clone();
        let msg_copy = message.clone();
        let loc_copy = format!("{}:{line}:{col}  {message}", open_file.display());
        let mut menu = vec![FloatingMenuItem::action(
            Some(Lucide::FileCode),
            nsh_core::t!("context.open"),
            None,
            false,
            move || store::open_diagnostic_location(open_file.clone(), line, col),
        )];
        menu.extend(selection.action());
        menu.push(FloatingMenuItem::action(
            Some(Lucide::Copy),
            nsh_core::t!("context.copy_message"),
            None,
            false,
            move || copy(msg_copy.clone()),
        ));
        menu.push(FloatingMenuItem::action(
            Some(Lucide::Copy),
            nsh_core::t!("context.copy_message_location"),
            None,
            false,
            move || copy(loc_copy.clone()),
        ));
        menu.push(FloatingMenuItem::action(
            Some(Lucide::Copy),
            nsh_core::t!("tab_menu.copy_abs"),
            None,
            false,
            move || store::copy_path(&copy_file, store::CopyPathKind::Absolute),
        ));
        let fix_diag = menu_diagnostic.clone();
        menu.push(FloatingMenuItem::divider());
        menu.push(FloatingMenuItem::action(
            Some(Lucide::Sparkles),
            nsh_core::t!("ai.fix_action"),
            None,
            fix_diag.file.as_os_str().is_empty(),
            move || store::ai::fix(fix_diag.clone()),
        ));
        if !code.is_empty() {
            let error_code = code.clone();
            menu.push(FloatingMenuItem::action(
                Some(Lucide::BookOpen),
                nsh_core::t!("hilog.search_error"),
                None,
                false,
                move || store::source::reference::open_query(error_code.clone()),
            ));
        }
        show_floating_context_menu(event.page_position, menu)
    })
}

fn file_header(
    path: PathBuf,
    n: usize,
    closed: bool,
    filter: Signal<Filter>,
    rows: crate::controls::rows::Rows,
    rank: usize,
    editable: bool,
) -> View {
    // The report already invalidates this header on project changes. Opening
    // a result in the editor must not invalidate every linter row.
    let root = untracked(store::current_project_root);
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
        rows.group(rank, !closed, move || {
            filter.update(|f| {
                if !f.collapsed.remove(&target) {
                    f.collapsed.insert(target.clone());
                }
            })
        })
        .flex_1()
        .min_w(px(0.))
        .h_full()
        .flex_row()
        .gap_1p5()
        .items_center()
        .test_id("inspection.group")
        .hover(|s| s.bg(|| theme().accent))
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
    if editable && inspection::fixable(&path) {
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

fn list(filter: Signal<Filter>, rows: crate::controls::rows::Rows) -> View {
    let all = inspection::rows();
    let filter_state = filter.get();
    let mut groups = BTreeMap::new();
    for item in all.iter().filter(|d| filter_state.accepts(d)) {
        groups.entry(&item.file).or_insert_with(Vec::new).push(item);
    }
    let selection = Selection::new();
    let mut content = selection.area(view().w_full().flex_col().py_1());
    if let Some((message, failed)) = report().with(|s| {
        if !s.workspace {
            None
        } else if s.busy {
            Some((nsh_core::t!("inspection.running").to_string(), false))
        } else {
            s.error.clone().map(|message| (message, true))
        }
    }) {
        content = content.child(text(message).px_3().py_1().text_size(px(12.)).text_color(
            move || {
                if failed {
                    theme().destructive
                } else {
                    theme().muted_foreground
                }
            },
        ));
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
    let mut rank = 0;
    for (path, items) in groups {
        let closed = filter_state.collapsed.contains(path);
        content = content.child(file_header(
            path.clone(),
            items.len(),
            closed,
            filter,
            rows,
            rank,
            true,
        ));
        rank += 1;
        if !closed {
            for item in items {
                let at = rank;
                rank += 1;
                content = content.child(issue(item, rows.leaf(move || at, 1), false, selection));
            }
        }
    }
    content
}

fn cleanup_preview() -> View {
    let pending = report().with(|s| s.pending.clone());
    let root = store::current_project_root();
    let mut files = view().flex_col().w_full();
    for item in &pending {
        files = files.child(
            text(format!(
                "{}.{} · {}",
                item.kind,
                item.name,
                item.file
                    .strip_prefix(&root)
                    .unwrap_or(&item.file)
                    .display()
            ))
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground),
        );
    }
    view()
        .flex_col()
        .px_3()
        .py_1()
        .gap_1()
        .bg(|| theme().accent)
        .child(
            row()
                .w_full()
                .child(
                    text(format!(
                        "{} ({})",
                        nsh_core::t!("inspection.confirm_cleanup"),
                        pending.len()
                    ))
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(12.))
                    .text_color(|| theme().foreground),
                )
                .child(
                    secondary_button(tr("modals.cancel"), inspection::cancel_cleanup)
                        .test_id("inspection.cancel_cleanup"),
                )
                .child(
                    primary_button(tr("inspection.remove_unused"), inspection::clean)
                        .test_id("inspection.confirm_cleanup"),
                ),
        )
        .child(scroll().w_full().max_h(px(72.)).child(files))
}

pub fn problems_panel() -> impl IntoElement {
    let rows = crate::controls::rows::Rows::new();
    let filter = signal(Filter::default());
    view()
        .size_full()
        .min_h(px(0.))
        .flex_col()
        .child(toolbar(filter))
        .child(when(
            || report().with(|s| !s.pending.is_empty()),
            || dynamic(cleanup_preview),
        ))
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(dynamic(move || list(filter, rows))),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;
    use open_deveco_core::UnusedResource;
    use std::sync::Arc;

    #[component]
    fn FilteredProblems() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::ZhCn);
        let unused = UnusedResource {
            file: "string.json".into(),
            line: 1,
            kind: "string".into(),
            name: "label".into(),
            revision: [0; 32],
        };
        let diagnostic = Diagnostic {
            file: unused.file.clone(),
            line: 1,
            column: 1,
            severity: Severity::Warning,
            code: Some("ohos-unused-resource".into()),
            message: "Unused resource · string.label".into(),
            range: None,
        };
        let missing = Diagnostic {
            severity: Severity::Error,
            code: Some("@i18n/translation-not-provided".into()),
            message: "Translation not provided · en_US".into(),
            ..diagnostic.clone()
        };
        report().set(inspection::Report {
            workspace: true,
            unused: Arc::new(vec![unused]),
            items: Some(Arc::new(vec![diagnostic, missing])),
            ..Default::default()
        });
        problems_panel()
    }

    #[test]
    fn localized_filters_disable_empty_cleanup_and_clear_preserves_collapsed_files()
    -> Result<(), String> {
        let config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<FilteredProblems>());
        let mut app = Headless::start(config).unwrap();
        app.wait_for("缺少翻译 · en_US")?;
        app.wait_for("id:inspection.remove_unused")?;
        assert!(app.screen().enabled("id:inspection.remove_all")?);
        app.press("id:panels.sev_err")?;
        assert!(!app.screen().enabled("id:inspection.remove_all")?);
        app.type_text("id:inspection.filter", "缺少翻译")?;
        app.wait_for("缺少翻译 · en_US")?;
        app.press("id:inspection.group")?;
        app.press("id:inspection.clear")?;
        assert_eq!(app.screen().count("id:inspection.problem")?, 0);
        assert!(app.screen().enabled("id:inspection.remove_all")?);
        app.press("id:inspection.group")?;
        assert_eq!(app.screen().count("id:inspection.problem")?, 2);
        Ok(())
    }
}
