//! Tools → API Change Assistant.
use crate::{
    controls::{
        badge_pill, button, code, icon_button, icon_menu, icon_menu_check_action, lucide_icon,
        menu_action, modal_backdrop, modal_shell, popup_menu, primary_button, scope_chip,
        secondary_button, text_field,
    },
    i18n::tr,
    icons::Lucide,
    store::{
        self, BottomTab,
        migration::{self, MigrateGroup, assistant},
    },
};
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::{
    DiagnosticSeverity,
    migration::{MigrationCategory, MigrationChange, MigrationReportFormat},
};
use std::collections::BTreeSet;

fn row() -> View {
    view().flex_row().items_center().gap_2().min_w(px(0.))
}
fn label(value: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(value)
        .text_size(px(12.5))
        .text_color(|| theme().foreground)
}
fn trigger(
    id: &'static str,
    width: f32,
    value: impl Fn() -> SharedString + Copy + 'static,
) -> View {
    row()
        .accessible(true)
        .label(value)
        .focusable(true)
        .cursor_pointer()
        .disabled_style(|s| s.opacity(0.65))
        .w(px(width))
        .h(px(29.))
        .px_2()
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().input)
        .test_id(id)
        .hover(|s| {
            s.bg(|| theme().accent)
                .border_color(|| theme().ring.opacity(0.65))
        })
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(
            text(value)
                .text_size(px(12.))
                .text_color(|| theme().foreground)
                .truncate()
                .flex_1()
                .min_w(px(0.)),
        )
        .child(lucide_icon(Lucide::ChevronDown, 13., || {
            color(theme().muted_foreground)
        }))
}
fn versions(source: bool) -> impl IntoElement {
    let id = if source {
        "migration.from"
    } else {
        "migration.to"
    };
    popup_menu()
        .trigger(
            trigger(id, 146., move || {
                assistant().with(|s| {
                    s.levels
                        .get(&if source { s.from } else { s.to })
                        .cloned()
                        .unwrap_or_else(|| nsh_core::t!("migration.no_version"))
                        .into()
                })
            })
            .disabled(|| assistant().with(|a| a.busy || !a.has_version_pair())),
        )
        .child(dynamic(move || {
            let (levels, from, to) = assistant().with(|a| (a.levels.clone(), a.from, a.to));
            levels
                .into_iter()
                .filter(|(n, _)| if source { *n < to } else { *n > from })
                .map(|(n, name)| {
                    menu_action(name, move || {
                        assistant().update(|s| {
                            if source {
                                s.from = n
                            } else {
                                s.to = n
                            }
                            s.report = None;
                            s.error = None;
                        })
                    })
                    .disabled(|| assistant().with(|s| s.busy))
                    .test_id(&format!("{id}.{n}"))
                    .into_element()
                })
                .collect::<Vec<_>>()
        }))
}
fn modules() -> impl IntoElement {
    // Toggling several modules in one pass must not replace the focused menu item.
    let modules = computed(|| assistant().with(|s| s.modules.clone()));
    popup_menu()
        .trigger(
            trigger("migration.modules", 131., || {
                assistant().with(|s| {
                    if s.modules.is_empty() {
                        return tr("migration.no_modules")();
                    }
                    if s.excluded.is_empty() {
                        return tr("migration.all")();
                    }
                    if s.modules.len() == s.excluded.len() {
                        return tr("migration.select_modules")();
                    }
                    s.modules
                        .iter()
                        .filter(|name| !s.excluded.contains(*name))
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                        .into()
                })
            })
            .disabled(|| assistant().with(|a| a.busy || a.modules.is_empty())),
        )
        .child(dynamic(move || {
            std::iter::once(None)
                .chain(modules.get().into_iter().map(Some))
                .enumerate()
                .map(|(i, module)| {
                    let name = module.clone();
                    let title = name
                        .clone()
                        .map(SharedString::from)
                        .unwrap_or_else(tr("migration.all"));
                    let checked = computed(move || {
                        assistant().with(|s| {
                            name.as_ref()
                                .map_or(s.excluded.is_empty(), |m| !s.excluded.contains(m))
                        })
                    });
                    icon_menu_check_action(
                        move || checked.get(),
                        title.clone(),
                        move || {
                            assistant().update(|s| {
                                if let Some(name) = &module {
                                    if !s.excluded.remove(name) {
                                        s.excluded.insert(name.clone());
                                    }
                                } else if s.excluded.is_empty() {
                                    s.excluded.extend(s.modules.iter().cloned());
                                } else {
                                    s.excluded.clear()
                                }
                                s.report = None;
                                s.error = None;
                            })
                        },
                    )
                    .role(AccessibilityRole::MenuItemCheckbox)
                    .accessibility_label(title)
                    .checked(move || Some(checked.get()))
                    .close_on_select(false)
                    .disabled(|| assistant().with(|s| s.busy))
                    .test_id(&format!("migration.module.{i}"))
                    .into_element()
                })
                .collect::<Vec<_>>()
        }))
}

fn toolbar() -> View {
    row()
        .w_full()
        .px_3()
        .py_2()
        .flex_wrap()
        .flex_shrink_0()
        .child(modules())
        .child(
            row()
                .child(label(tr("migration.differences")))
                .child(versions(true)),
        )
        .child(
            row()
                .child(label(tr("migration.to_label")))
                .child(versions(false)),
        )
        .child(dynamic(|| {
            if assistant().with(|a| a.busy) {
                secondary_button(tr("modals.cancel"), migration::cancel).test_id("migration.cancel")
            } else {
                secondary_button(tr("migration.start"), migration::scan)
                    .test_id("migration.start")
                    .border_color(|| theme().primary)
                    .disabled(|| assistant().with(|a| !a.valid()))
            }
        }))
        .child(view().flex_1())
        .child(
            primary_button(tr("migration.settings"), || {
                assistant().update(|a| a.settings = true)
            })
            .test_id("migration.settings")
            .disabled(|| assistant().with(|a| a.busy)),
        )
}
fn results(collapsed: Signal<BTreeSet<String>>) -> View {
    let a = assistant().get();
    let mut body = view().w_full().flex_col().min_w(px(0.)).px_2();
    if let Some(error) = a.error {
        return body.child(super::error_banner(move || error.clone().into()));
    }
    if a.busy {
        return body.child(label(tr("migration.busy")));
    }
    let Some(report) = a.report else {
        if !a.has_version_pair() {
            return body.child(label(tr("migration.sdk")));
        }
        return body;
    };
    let root = store::current_project_root();
    body = body.child(label(format!(
        "{}  {}     {}  {}",
        tr("migration.files")(),
        report.files,
        tr("migration.findings")(),
        report.findings.len()
    )));
    for group in report.findings.chunk_by(|a, b| a.module == b.module) {
        let module = group[0].module.clone();
        let closed = collapsed.with(|set| set.contains(&module));
        body = body.child(
            button()
                .w_full()
                .h(px(26.))
                .px_1()
                .gap_1()
                .flex_row()
                .items_center()
                .hover(|s| s.bg(|| theme().accent))
                .child(lucide_icon(
                    if closed {
                        Lucide::ChevronRight
                    } else {
                        Lucide::ChevronDown
                    },
                    14.,
                    || color(theme().muted_foreground),
                ))
                .child(label(format!("{module}  ({})", group.len())))
                .test_id("migration.group")
                .on_press(move || {
                    collapsed.update(|s| {
                        if !s.remove(&module) {
                            s.insert(module.clone());
                        }
                    })
                }),
        );
        if closed {
            continue;
        }
        for finding in group {
            let d = &finding.diagnostic;
            let file = d.file.clone();
            let (line, col) = (d.line, d.column);
            let location = format!(
                "{}  {line}:{col}",
                file.strip_prefix(&root).unwrap_or(&file).display()
            );
            let desc = d.message.clone();
            body = body.child(
                button()
                    .w_full()
                    .h(px(25.))
                    .min_w(px(0.))
                    .pl_6()
                    .pr_2()
                    .flex_row()
                    .gap_2()
                    .items_center()
                    .test_id("migration.result")
                    .hover(|s| s.bg(|| theme().accent))
                    .child(lucide_icon(Lucide::CircleExclamationPoint, 14., || {
                        color(theme().muted_foreground)
                    }))
                    .child(
                        text(desc.clone())
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        text(location.clone())
                            .max_w(relative(0.43))
                            .truncate()
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    )
                    .tooltip(crate::controls::hint_tooltip(SharedString::from(format!(
                        "{desc}  {location}"
                    ))))
                    .on_press(move || store::open_diagnostic_location(file.clone(), line, col)),
            );
        }
    }
    body
}
pub(crate) fn panel() -> View {
    let collapsed = signal(BTreeSet::new());
    view()
        .size_full()
        .min_h(px(0.))
        .flex_col()
        .test_id("migration.panel")
        .child(
            super::tool_header()
                .child(super::panel_title(BottomTab::ApiChange))
                .child(view().flex_1())
                .child(
                    icon_menu(Lucide::EllipsisVertical, "migration.options", 26.)
                        .child(menu_action(
                            || {
                                if store::bottom_panel_maximized() {
                                    tr("terminal.restore")()
                                } else {
                                    tr("terminal.maximize")()
                                }
                            },
                            store::toggle_bottom_maximize,
                        ))
                        .child(menu_action(
                            tr("explorer.hide_tool"),
                            store::toggle_bottom_panel,
                        )),
                )
                .child(super::hide_tool()),
        )
        .child(toolbar())
        .child(
            scroll()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(dynamic(move || results(collapsed))),
        )
}

fn close() {
    assistant().update(|s| s.settings = false)
}
pub(crate) fn settings() -> View {
    crate::modals::dismiss_on_escape(close);
    let draft = signal(assistant().with_untracked(|a| a.memory.to_string()));
    let value = move || draft.with(|d| d.trim().parse::<u32>().ok().filter(|v| *v > 0));
    let save = move || {
        if let Some(n) = value() {
            assistant().update(|a| {
                a.memory = n;
                a.settings = false
            })
        }
    };
    let help = signal(false);
    modal_backdrop(
        tr("migration.settings"),
        modal_shell(364.)
            .test_id("migration.dialog")
            .child(
                row()
                    .child(label(tr("migration.settings")))
                    .child(view().flex_1())
                    .child(icon_button(Lucide::X, tr("modals.cancel"), || false, close)),
            )
            .child(
                row().px_2().child(label(tr("migration.memory"))).child(
                    text_field()
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(26.))
                        .auto_focus(true)
                        .test_id("migration.memory")
                        .value(move || draft.get())
                        .on_change(move |s: &str| draft.set(s.to_owned()))
                        .on_submit(move |_: &str| save()),
                ),
            )
            .child(when(move || help.get(), || label(tr("migration.help"))))
            .child(
                row()
                    .child(icon_button(
                        Lucide::Info,
                        tr("migration.help"),
                        move || help.get(),
                        move || help.update(|v| *v = !*v),
                    ))
                    .child(view().flex_1())
                    .child(
                        secondary_button(tr("modals.cancel"), close).test_id("migration.dismiss"),
                    )
                    .child(
                        primary_button(tr("modals.ok"), save)
                            .disabled(move || value().is_none())
                            .test_id("migration.save"),
                    ),
            ),
    )
}

fn category_key(category: MigrationCategory) -> &'static str {
    match category {
        MigrationCategory::Api => "migration.cat_api",
        MigrationCategory::Dependency => "migration.cat_dependency",
        MigrationCategory::Configuration => "migration.cat_configuration",
        MigrationCategory::Model => "migration.cat_model",
        MigrationCategory::Permission => "migration.cat_permission",
    }
}

fn severity_key(severity: DiagnosticSeverity) -> &'static str {
    match severity {
        DiagnosticSeverity::Error => "migration.sev_error",
        DiagnosticSeverity::Warning => "migration.sev_warning",
        DiagnosticSeverity::Information => "migration.sev_info",
        DiagnosticSeverity::Hint => "migration.sev_hint",
    }
}

fn severity_color(severity: DiagnosticSeverity) -> AdaptiveColor {
    match severity {
        DiagnosticSeverity::Error => theme().destructive,
        DiagnosticSeverity::Warning => crate::theme::warning(),
        DiagnosticSeverity::Information => theme().ring,
        DiagnosticSeverity::Hint => theme().muted_foreground,
    }
}

fn migrate_ready() -> bool {
    assistant().with(|a| {
        !a.busy
            && !a.migrate_applying
            && a.valid()
            && a.has_version_pair()
            && !a.migrate_categories.is_empty()
    })
}

fn migrate_toolbar() -> View {
    row()
        .w_full()
        .px_3()
        .py_2()
        .flex_wrap()
        .flex_shrink_0()
        .child(modules())
        .child(
            row()
                .child(label(tr("migration.differences")))
                .child(versions(true)),
        )
        .child(
            row()
                .child(label(tr("migration.to_label")))
                .child(versions(false)),
        )
        .child(dynamic(|| {
            if assistant().with(|a| a.busy || a.migrate_applying) {
                secondary_button(tr("modals.cancel"), migration::cancel)
                    .test_id("migration.migrate.cancel")
            } else {
                secondary_button(tr("migration.migrate_start"), migration::migrate_scan)
                    .test_id("migration.migrate.start")
                    .border_color(|| theme().primary)
                    .disabled(|| !migrate_ready())
            }
        }))
        .child(view().flex_1())
        .child(
            primary_button(tr("migration.settings"), || {
                assistant().update(|a| a.settings = true)
            })
            .test_id("migration.migrate.settings")
            .disabled(|| assistant().with(|a| a.busy || a.migrate_applying)),
        )
}

fn migrate_steps() -> View {
    let step = assistant().with(|a| a.migrate_step);
    let mut bar = row()
        .w_full()
        .px_3()
        .py_1()
        .flex_shrink_0()
        .border_b_1()
        .border_color(|| theme().border);
    let entries = [
        (
            0u8,
            "migration.step_prepare",
            "migration.step.prepare",
            true,
        ),
        (
            1,
            "migration.step_review",
            "migration.step.review",
            assistant().with(|a| a.migrate_plan.is_some()),
        ),
        (
            2,
            "migration.step_report",
            "migration.step.report",
            assistant().with(|a| a.migrate_step == 2 || !a.migrate_applied.is_empty()),
        ),
    ];
    for (index, (value, key, id, enabled)) in entries.into_iter().enumerate() {
        if index > 0 {
            bar = bar.child(lucide_icon(Lucide::ChevronRight, 13., || {
                color(theme().muted_foreground)
            }));
        }
        bar = bar.child(
            scope_chip(
                SharedString::from(format!("{} · {}", index + 1, tr(key)())),
                move || step == value,
                move || migration::migrate_set_step(value),
            )
            .test_id(id)
            .disabled(move || !enabled || assistant().with(|a| a.migrate_applying)),
        );
    }
    bar
}

fn prepare_step() -> AnyElement {
    let a = assistant().get();
    let mut categories = view().w_full().flex_row().flex_wrap().gap_1();
    for category in MigrationCategory::ALL {
        categories = categories.child(
            scope_chip(
                tr(category_key(category)),
                move || assistant().with(|s| s.migrate_categories.contains(&category)),
                move || migration::migrate_toggle_category(category),
            )
            .test_id(&format!("migration.cat.{}", category.id())),
        );
    }
    let mut body = view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .p_3()
        .gap_2()
        .flex_col()
        .test_id("migration.prepare")
        .child(label(tr("migration.migrate_hint")))
        .child(label(tr("migration.categories")))
        .child(categories);
    if let Some(error) = a.migrate_error {
        body = body.child(
            text(SharedString::from(error))
                .text_size(px(12.5))
                .text_color(|| theme().destructive),
        );
    }
    if a.migrate_plan.is_some() {
        body = body.child(
            secondary_button(tr("migration.step_review"), || {
                migration::migrate_set_step(1)
            })
            .test_id("migration.review_open"),
        );
    }
    body.into_element()
}

fn change_row(change: &MigrationChange, index: usize) -> View {
    let selected = assistant().with(|a| a.migrate_selected.contains(&change.id));
    let previewing = assistant().with(|a| a.migrate_preview.as_deref() == Some(change.id.as_str()));
    let id = change.id.clone();
    let preview_id = change.id.clone();
    let applicable = change.applicable();
    let root = store::current_project_root();
    let file = change
        .file
        .strip_prefix(&root)
        .unwrap_or(&change.file)
        .display()
        .to_string();
    view()
        .w_full()
        .min_w(px(0.))
        .h(px(28.))
        .flex_row()
        .items_center()
        .gap_1()
        .px_1()
        .rounded(px(4.))
        .when(previewing, |v| v.bg(|| theme().accent))
        .hover(|s| s.bg(|| theme().muted))
        .child(
            icon_button(
                if selected {
                    Lucide::SquareCheck
                } else {
                    Lucide::Square
                },
                tr(if selected {
                    "migration.deselect"
                } else {
                    "migration.select"
                }),
                move || selected,
                move || {
                    if applicable {
                        migration::migrate_toggle_change(id.clone())
                    }
                },
            )
            .test_id(&format!("migration.change.toggle.{index}"))
            .disabled(move || !applicable)
            .disabled_style(|s| s.opacity(0.4)),
        )
        .child(
            button()
                .flex_1()
                .min_w(px(0.))
                .h(px(26.))
                .px_1()
                .flex_row()
                .items_center()
                .gap_1p5()
                .justify_start()
                .on_press(move || migration::migrate_preview_change(preview_id.clone()))
                .test_id(&format!("migration.change.{index}"))
                .child(
                    text(SharedString::from(format!(
                        "{} · {}",
                        tr(category_key(change.category))(),
                        tr(severity_key(change.severity))()
                    )))
                    .text_size(px(10.5))
                    .text_color(|| theme().muted_foreground)
                    .flex_shrink_0(),
                )
                .child(
                    text(SharedString::from(change.title.clone()))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                )
                .when(change.manual, |row| {
                    row.child(
                        text(tr("migration.manual"))
                            .text_size(px(10.))
                            .text_color(crate::theme::warning),
                    )
                })
                .child(
                    text(SharedString::from(file))
                        .max_w(relative(0.35))
                        .truncate()
                        .text_size(px(10.5))
                        .text_color(|| theme().muted_foreground),
                ),
        )
}

type ChangeGroup<'a> = (String, String, Vec<(usize, &'a MigrationChange)>);

fn grouped_changes(
    a: &store::migration::Assistant,
    collapsed: Signal<BTreeSet<String>>,
) -> AnyElement {
    let Some(plan) = &a.migrate_plan else {
        return view().into_element();
    };
    let mut list = view().w_full().flex_col().gap_1();
    let mut groups: Vec<ChangeGroup> = Vec::new();
    match a.migrate_group {
        MigrateGroup::Category => {
            for category in MigrationCategory::ALL {
                let items: Vec<_> = plan
                    .changes
                    .iter()
                    .enumerate()
                    .filter(|(_, change)| change.category == category)
                    .collect();
                if !items.is_empty() {
                    groups.push((
                        format!("cat:{}", category.id()),
                        nsh_core::t!(category_key(category)),
                        items,
                    ));
                }
            }
        }
        MigrateGroup::Severity => {
            for severity in [
                DiagnosticSeverity::Error,
                DiagnosticSeverity::Warning,
                DiagnosticSeverity::Information,
                DiagnosticSeverity::Hint,
            ] {
                let items: Vec<_> = plan
                    .changes
                    .iter()
                    .enumerate()
                    .filter(|(_, change)| change.severity == severity)
                    .collect();
                if !items.is_empty() {
                    let slug = match severity {
                        DiagnosticSeverity::Error => "error",
                        DiagnosticSeverity::Warning => "warning",
                        DiagnosticSeverity::Information => "info",
                        DiagnosticSeverity::Hint => "hint",
                    };
                    groups.push((
                        format!("sev:{slug}"),
                        nsh_core::t!(severity_key(severity)),
                        items,
                    ));
                }
            }
        }
    }
    for (key, label_text, items) in groups {
        let closed = collapsed.with(|set| set.contains(&key));
        let toggle_key = key.clone();
        list = list.child(
            button()
                .w_full()
                .h(px(24.))
                .px_1()
                .flex_row()
                .items_center()
                .gap_1()
                .justify_start()
                .hover(|s| s.bg(|| theme().accent))
                .test_id(&format!("migration.mgroup.{}", key.replace(':', "-")))
                .on_press(move || {
                    collapsed.update(|set| {
                        if !set.remove(&toggle_key) {
                            set.insert(toggle_key.clone());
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
                .child(
                    text(SharedString::from(format!(
                        "{label_text} ({})",
                        items.len()
                    )))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
                ),
        );
        if closed {
            continue;
        }
        for (index, change) in items {
            list = list.child(change_row(change, index));
        }
    }
    list.into_element()
}

fn preview_pane(a: &store::migration::Assistant) -> AnyElement {
    let Some(plan) = &a.migrate_plan else {
        return view().into_element();
    };
    let Some(preview_id) = a.migrate_preview.as_deref() else {
        return view()
            .p_3()
            .child(label(tr("migration.select_change")))
            .into_element();
    };
    let Some(change) = plan.changes.iter().find(|c| c.id == preview_id) else {
        return view()
            .p_3()
            .child(label(tr("migration.select_change")))
            .into_element();
    };
    let root = store::current_project_root();
    let file = change
        .file
        .strip_prefix(&root)
        .unwrap_or(&change.file)
        .display()
        .to_string();
    let severity = change.severity;
    let category = change.category;
    let mut body = view()
        .w_full()
        .h_full()
        .min_h(px(0.))
        .p_2()
        .flex_col()
        .gap_2()
        .test_id("migration.preview")
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1()
                .flex_wrap()
                .child(
                    text(SharedString::from(change.title.clone()))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(13.)),
                )
                .child(badge_pill(tr(severity_key(severity)), move || {
                    severity_color(severity)
                }))
                .child(badge_pill(tr(category_key(category)), || {
                    theme().muted_foreground
                })),
        )
        .child(
            text(SharedString::from(format!(
                "{file} · {}:{}",
                change.line, change.column
            )))
            .truncate()
            .text_size(px(11.5))
            .text_color(|| theme().muted_foreground),
        )
        .child(
            text(SharedString::from(change.detail.clone()))
                .text_size(px(12.5))
                .text_color(|| theme().foreground)
                .whitespace_normal(),
        );
    if change.applicable() {
        body = body.child(
            row()
                .child(
                    scope_chip(
                        tr("compare.split"),
                        || !assistant().with(|a| a.migrate_unified),
                        || migration::migrate_set_unified(false),
                    )
                    .test_id("migration.diff.split"),
                )
                .child(
                    scope_chip(
                        tr("compare.unified"),
                        || assistant().with(|a| a.migrate_unified),
                        || migration::migrate_set_unified(true),
                    )
                    .test_id("migration.diff.unified"),
                ),
        );
        body = body.child(
            view()
                .w_full()
                .test_id("migration.diff")
                .child(code::diff_preview(
                    "migration-diff",
                    change.before.clone(),
                    change.after.clone(),
                    assistant().with(|a| a.migrate_unified),
                    200.,
                )),
        );
    } else {
        body = body.child(
            text(tr("migration.manual_hint"))
                .text_size(px(12.5))
                .text_color(crate::theme::warning)
                .whitespace_normal(),
        );
    }
    scroll()
        .w_full()
        .h_full()
        .min_h(px(0.))
        .child(body)
        .into_element()
}

fn review_step(collapsed: Signal<BTreeSet<String>>) -> AnyElement {
    let a = assistant().get();
    let Some(plan) = &a.migrate_plan else {
        return view()
            .w_full()
            .p_3()
            .child(label(tr("migration.empty_plan")))
            .into_element();
    };
    let selected = plan
        .changes
        .iter()
        .filter(|change| a.migrate_selected.contains(&change.id))
        .count();
    let applicable = plan.changes.iter().filter(|c| c.applicable()).count();
    let manual = plan.changes.iter().filter(|c| c.manual).count();
    let header = view()
        .w_full()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap_2()
        .px_3()
        .py_1p5()
        .child(
            text(SharedString::from(format!(
                "{} {} / {}  ·  {} {}  ·  {} {}  ·  {} {}",
                tr("migration.files")(),
                plan.files,
                plan.changes.len(),
                tr("migration.selected")(),
                selected,
                tr("migration.manual")(),
                manual,
                tr("migration.applicable")(),
                applicable,
            )))
            .text_size(px(12.5))
            .text_color(|| theme().foreground)
            .flex_1()
            .min_w(px(0.)),
        )
        .child(
            scope_chip(
                tr("migration.group_category"),
                || assistant().with(|a| a.migrate_group == MigrateGroup::Category),
                || migration::migrate_set_group(MigrateGroup::Category),
            )
            .test_id("migration.group.category"),
        )
        .child(
            scope_chip(
                tr("migration.group_severity"),
                || assistant().with(|a| a.migrate_group == MigrateGroup::Severity),
                || migration::migrate_set_group(MigrateGroup::Severity),
            )
            .test_id("migration.group.severity"),
        )
        .child(
            secondary_button(tr("migration.select_all"), || {
                migration::migrate_select_all(true)
            })
            .test_id("migration.select.all"),
        )
        .child(
            secondary_button(tr("migration.select_none"), || {
                migration::migrate_select_all(false)
            })
            .test_id("migration.select.none"),
        )
        .child(
            primary_button(
                SharedString::from(format!("{} ({selected})", tr("migration.apply_selected")())),
                migration::migrate_request_confirm,
            )
            .test_id("migration.apply")
            .disabled(move || {
                assistant().with(|a| {
                    a.migrate_applying
                        || !a.migrate_selected.iter().any(|id| {
                            a.migrate_plan.as_ref().is_some_and(|plan| {
                                plan.changes.iter().any(|c| c.id == *id && c.applicable())
                            })
                        })
                })
            }),
        );
    let mut body = view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .test_id("migration.review");
    if let Some(error) = &a.migrate_error {
        body = body.child(
            text(SharedString::from(error.clone()))
                .text_size(px(12.5))
                .text_color(|| theme().destructive),
        );
    }
    if a.busy {
        body = body.child(label(tr("migration.migrate_scanning")));
    }
    body.child(header)
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .flex_row()
                .border_t_1()
                .border_color(|| theme().border)
                .child(
                    view()
                        .w(px(330.))
                        .min_w(px(0.))
                        .h_full()
                        .flex_shrink_0()
                        .border_r_1()
                        .border_color(|| theme().border)
                        .child(
                            scroll()
                                .w_full()
                                .h_full()
                                .min_h(px(0.))
                                .child(view().w_full().p_2().child(grouped_changes(&a, collapsed))),
                        ),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .h_full()
                        .min_h(px(0.))
                        .child(preview_pane(&a)),
                ),
        )
        .into_element()
}

fn report_step() -> AnyElement {
    let a = assistant().get();
    let Some(plan) = &a.migrate_plan else {
        return view()
            .w_full()
            .p_3()
            .child(label(tr("migration.empty_plan")))
            .into_element();
    };
    let applied = plan
        .changes
        .iter()
        .filter(|change| a.migrate_applied.contains(&change.id))
        .count();
    let manual = plan.changes.iter().filter(|c| c.manual).count();
    let pending = plan.changes.len().saturating_sub(applied + manual);
    let mut body = view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .p_3()
        .gap_2()
        .flex_col()
        .test_id("migration.report")
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    text(SharedString::from(nsh_core::t!(
                        "migration.report_summary",
                        applied = applied,
                        pending = pending,
                        manual = manual,
                        total = plan.changes.len()
                    )))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_1()
                    .min_w(px(0.)),
                )
                .child(
                    secondary_button(tr("migration.export_md"), || {
                        migration::migrate_export(MigrationReportFormat::Markdown, "md")
                    })
                    .test_id("migration.export.md"),
                )
                .child(
                    secondary_button(tr("migration.export_html"), || {
                        migration::migrate_export(MigrationReportFormat::Html, "html")
                    })
                    .test_id("migration.export.html"),
                ),
        );
    if let Some(note) = &a.migrate_note {
        body = body.child(label(SharedString::from(note.clone())));
    }
    if let Some(error) = &a.migrate_error {
        body = body.child(
            text(SharedString::from(error.clone()))
                .text_size(px(12.5))
                .text_color(|| theme().destructive),
        );
    }
    for note in &plan.notes {
        body = body.child(
            text(SharedString::from(note.clone()))
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    let mut list = view().w_full().flex_col().gap_1();
    for (index, change) in plan.changes.iter().enumerate() {
        let is_applied = a.migrate_applied.contains(&change.id);
        let file = change
            .file
            .strip_prefix(store::current_project_root())
            .unwrap_or(&change.file)
            .display()
            .to_string();
        list = list.child(
            view()
                .w_full()
                .min_w(px(0.))
                .flex_row()
                .items_center()
                .gap_2()
                .test_id(&format!("migration.report.change.{index}"))
                .child(lucide_icon(
                    if is_applied {
                        Lucide::CircleCheck
                    } else {
                        Lucide::Circle
                    },
                    13.,
                    move || {
                        color(if is_applied {
                            crate::theme::success()
                        } else {
                            theme().muted_foreground
                        })
                    },
                ))
                .child(
                    text(SharedString::from(format!(
                        "{} · {} · {}",
                        tr(category_key(change.category))(),
                        tr(severity_key(change.severity))(),
                        change.title
                    )))
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.)),
                )
                .child(
                    text(SharedString::from(file))
                        .max_w(relative(0.35))
                        .truncate()
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(tr(if change.manual {
                        "migration.manual"
                    } else if is_applied {
                        "migration.status_applied"
                    } else {
                        "migration.status_pending"
                    }))
                    .text_size(px(10.5))
                    .text_color(|| theme().muted_foreground),
                ),
        );
    }
    body.child(scroll().w_full().flex_1().min_h(px(0.)).child(list))
        .into_element()
}

fn confirm_modal() -> AnyElement {
    let (count, files) = assistant().with(|a| {
        let Some(plan) = &a.migrate_plan else {
            return (0, Vec::new());
        };
        let selected: Vec<_> = plan
            .changes
            .iter()
            .filter(|c| a.migrate_selected.contains(&c.id) && c.applicable())
            .collect();
        let files = selected
            .iter()
            .map(|c| c.file.display().to_string())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        (selected.len(), files)
    });
    modal_backdrop(
        tr("migration.confirm_title"),
        modal_shell(440.)
            .test_id("migration.confirm")
            .child(
                text(tr("migration.confirm_title"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.)),
            )
            .child(
                text(SharedString::from(nsh_core::t!(
                    "migration.confirm_body",
                    count = count,
                    files = files.len()
                )))
                .text_size(px(12.5))
                .whitespace_normal(),
            )
            .child(
                scroll().w_full().max_h(px(120.)).child(
                    view()
                        .w_full()
                        .flex_col()
                        .gap_1()
                        .children(files.into_iter().map(|file| {
                            text(SharedString::from(file))
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(|| theme().muted_foreground)
                        })),
                ),
            )
            .child(
                row()
                    .justify_end()
                    .child(
                        secondary_button(tr("modals.cancel"), migration::migrate_cancel_confirm)
                            .test_id("migration.confirm.cancel"),
                    )
                    .child(
                        primary_button(tr("migration.confirm_apply"), migration::migrate_apply)
                            .test_id("migration.confirm.apply"),
                    ),
            ),
    )
    .into_element()
}

pub(crate) fn migrate_panel() -> View {
    let collapsed = signal(BTreeSet::new());
    view()
        .size_full()
        .min_h(px(0.))
        .flex_col()
        .test_id("migration.migrate.panel")
        .child(
            super::tool_header()
                .child(super::panel_title(BottomTab::MigrateAssistant))
                .child(view().flex_1())
                .child(
                    icon_menu(Lucide::EllipsisVertical, "migration.migrate_options", 26.)
                        .child(menu_action(
                            || {
                                if store::bottom_panel_maximized() {
                                    tr("terminal.restore")()
                                } else {
                                    tr("terminal.maximize")()
                                }
                            },
                            store::toggle_bottom_maximize,
                        ))
                        .child(menu_action(
                            tr("explorer.hide_tool"),
                            store::toggle_bottom_panel,
                        )),
                )
                .child(super::hide_tool()),
        )
        .child(migrate_toolbar())
        .child(dynamic(migrate_steps))
        .child(dynamic(move || {
            if assistant().with(|a| a.migrate_step) == 0 {
                return vec![prepare_step()];
            }
            if assistant().with(|a| a.migrate_step) == 1 {
                return vec![review_step(collapsed)];
            }
            vec![report_step()]
        }))
        .child(dynamic(|| {
            if assistant().with(|a| a.migrate_confirm) {
                vec![confirm_modal()]
            } else {
                Vec::new()
            }
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;
    use open_deveco_core::migration::MigrationPlan;
    use std::sync::Arc;

    fn change(
        id: &str,
        category: MigrationCategory,
        severity: DiagnosticSeverity,
        manual: bool,
    ) -> MigrationChange {
        MigrationChange {
            id: id.into(),
            category,
            severity,
            module: "entry".into(),
            title: if manual {
                "Migrate FA module to Stage".into()
            } else {
                "Update model version".into()
            },
            detail: "Preview detail".into(),
            file: format!("/workspace/entry/{id}.json5").into(),
            line: 1,
            column: 1,
            before: "modelVersion:'4.0.0'".into(),
            after: "modelVersion:'5.0.0'".into(),
            symbol: "modelVersion".into(),
            code: Some("ohos-hvigor-model".into()),
            manual,
        }
    }

    #[component]
    fn MigrateHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        let cfg = change(
            "cfg",
            MigrationCategory::Configuration,
            DiagnosticSeverity::Warning,
            false,
        );
        let manual = change(
            "model",
            MigrationCategory::Model,
            DiagnosticSeverity::Warning,
            true,
        );
        let plan = MigrationPlan {
            files: 2,
            changes: vec![cfg.clone(), manual.clone()],
            notes: vec!["Review the FA model".into()],
        };
        assistant().update(|a| {
            a.migrate_visible = true;
            a.levels.insert(12, "API 12".into());
            a.levels.insert(26, "API 26".into());
            a.from = 12;
            a.to = 26;
            a.modules = vec!["entry".into()];
            a.migrate_categories = MigrationCategory::ALL.into_iter().collect();
            a.migrate_step = 1;
            a.migrate_plan = Some(Arc::new(plan));
            a.migrate_selected.insert(cfg.id.clone());
            a.migrate_preview = Some(cfg.id.clone());
            a.migrate_applied.insert(cfg.id.clone());
        });
        view().size_full().flex_col().child(migrate_panel())
    }

    #[test]
    fn migrate_assistant_groups_previews_diffs_confirms_and_exports() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MigrateHarness>());
        config.viewport = nsh_engine::Size::new(px(1150.), px(620.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:migration.migrate.panel")?;
        app.wait_for("id:migration.review")?;
        app.wait_for("id:migration.change.0")?;
        app.wait_for("id:migration.preview")?;
        app.wait_for("id:migration-diff")?;
        app.press("id:migration.diff.unified")?;
        app.wait_for("id:migration-diff")?;
        app.press("id:migration.group.severity")?;
        app.wait_for("id:migration.mgroup.sev-warning")?;
        app.press("id:migration.group.category")?;
        app.wait_for("id:migration.mgroup.cat-configuration")?;
        app.press("id:migration.apply")?;
        app.wait_for("id:migration.confirm")?;
        app.wait_for("Apply Migration Changes")?;
        app.press("id:migration.confirm.cancel")?;
        app.wait_for_gone("id:migration.confirm", std::time::Duration::from_secs(1))?;
        app.press("id:migration.step.report")?;
        app.wait_for("id:migration.report")?;
        app.wait_for("id:migration.export.md")?;
        app.wait_for("id:migration.export.html")?;
        app.wait_for("text:/Applied 1/")?;
        Ok(())
    }

    #[test]
    fn migration_manual_changes_are_not_selected_for_batch_apply() {
        let manual = change(
            "model",
            MigrationCategory::Model,
            DiagnosticSeverity::Warning,
            true,
        );
        assert!(!manual.applicable());
        let cfg = change(
            "cfg",
            MigrationCategory::Configuration,
            DiagnosticSeverity::Warning,
            false,
        );
        assert!(cfg.applicable());
    }
}
