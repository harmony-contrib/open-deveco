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
    migration::{MigrationCategory, MigrationChange, MigrationPlan, MigrationReportFormat},
};
use std::{collections::BTreeSet, path::Path};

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
                        title,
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
                        .child(super::maximize_menu_item(false))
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

#[derive(Clone, Default)]
struct SettingsReturn(Option<ElementRef>);

fn restore_migrate_focus() {
    if !migration::migrate_visible() {
        return;
    }
    crate::projects::local::<SettingsReturn>().with_untracked(|ret| {
        if let Some(panel) = ret.0 {
            crate::projects::after_render(move || panel.focus());
        }
    });
}

fn close() {
    assistant().update(|s| s.settings = false);
    restore_migrate_focus();
}
pub(crate) fn settings() -> View {
    escape_to(close);
    let draft = signal(assistant().with_untracked(|a| a.memory.to_string()));
    let value = move || draft.with(|d| d.trim().parse::<u32>().ok().filter(|v| *v > 0));
    let save = move || {
        if let Some(n) = value() {
            assistant().update(|a| {
                a.memory = n;
                a.settings = false
            });
            restore_migrate_focus();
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

fn escape_to(handler: impl Fn() + 'static) {
    nsh_core::element::on_key_with(
        "escape",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            over_focused: nsh_core::keymap::OverFocused::Always,
            ..Default::default()
        },
        move |_| handler(),
    );
}

fn model_manifest_change<'a>(
    plan: &'a MigrationPlan,
    root: &Path,
    hvigor: bool,
) -> Option<&'a MigrationChange> {
    plan.changes.iter().find(|change| {
        let relative = change.file.strip_prefix(root).unwrap_or(&change.file);
        if hvigor {
            relative == Path::new("hvigor/hvigor-config.json5")
                || relative == Path::new("hvigor-config.json5")
        } else {
            relative == Path::new("oh-package.json5")
        }
    })
}

#[allow(clippy::too_many_arguments)]
fn manifest_block(
    label_key: &'static str,
    upgrade_key: &'static str,
    add_key: &'static str,
    file: &'static str,
    current: Option<&str>,
    target: Option<&str>,
    change: Option<&MigrationChange>,
    unified: bool,
    test_id: &'static str,
    diff_id: &'static str,
) -> AnyElement {
    let applicable = change.filter(|change| change.applicable());
    let line = match (
        applicable,
        current.filter(|value| !value.is_empty()),
        target,
    ) {
        (Some(_), Some(from), Some(to)) if from != to => {
            nsh_core::t!(upgrade_key, from = from, to = to)
        }
        (Some(_), _, Some(to)) => nsh_core::t!(add_key, to = to),
        (None, _, Some(_)) => nsh_core::t!("migration.model_manifest_unchanged", file = file),
        _ => nsh_core::t!("migration.model_no_target"),
    };
    let mut block = view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_1()
        .test_id(test_id)
        .child(label(tr(label_key)))
        .child(
            text(SharedString::from(line))
                .text_size(px(12.5))
                .text_color(|| theme().foreground)
                .whitespace_normal(),
        );
    if let Some(change) = applicable {
        block = block.child(
            view()
                .w_full()
                .min_w(px(0.))
                .rounded(px(4.))
                .border_1()
                .border_color(|| theme().border)
                .overflow_hidden()
                .child(code::diff_preview(
                    diff_id,
                    change.before.clone(),
                    change.after.clone(),
                    unified,
                    180.,
                )),
        );
    }
    block.into_element()
}

fn model_section(focus: ElementRef) -> View {
    let selector = popup_menu()
        .trigger(
            trigger("migration.model.target", 132., move || {
                assistant().with(|s| {
                    s.model_target
                        .clone()
                        .map(SharedString::from)
                        .unwrap_or_else(|| tr("migration.model_no_target")())
                })
            })
            .disabled(|| {
                assistant().with(|s| s.model_busy || s.model_applying || s.model_targets.is_empty())
            }),
        )
        .child(dynamic(move || {
            let targets = assistant().with(|s| s.model_targets.clone());
            targets
                .into_iter()
                .map(|version| {
                    let choose = version.clone();
                    menu_action(version.clone(), move || {
                        let choose = choose.clone();
                        crate::projects::on_project(move || {
                            migration::migrate_model_set_target(choose);
                        })
                    })
                    .disabled(|| assistant().with(|s| s.model_busy || s.model_applying))
                    .test_id(&format!("migration.model.target.{version}"))
                    .into_element()
                })
                .collect::<Vec<_>>()
        }));
    let migrate_button = primary_button(
        tr("migration.model_migrate"),
        migration::migrate_model_request_confirm,
    )
    .element_ref(&focus)
    .test_id("migration.model.migrate")
    .disabled(|| {
        assistant().with(|s| {
            s.model_busy
                || s.model_applying
                || !s
                    .model_plan
                    .as_ref()
                    .is_some_and(|plan| plan.changes.iter().any(|change| change.applicable()))
        })
    });
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_2()
        .p_3()
        .rounded(px(6.))
        .border_1()
        .border_color(|| theme().border)
        .test_id("migration.model.section")
        .child(
            row()
                .w_full()
                .flex_wrap()
                .gap_2()
                .child(
                    text(tr("migration.model_title"))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(13.))
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(move || {
                        assistant().with(|a| {
                            SharedString::from(nsh_core::t!(
                                "migration.model_current",
                                hvigor = a.model_hvigor.clone().unwrap_or_else(|| {
                                    nsh_core::t!("migration.model_not_declared").to_string()
                                }),
                                ohpm = a.model_ohpm.clone().unwrap_or_else(|| {
                                    nsh_core::t!("migration.model_not_declared").to_string()
                                })
                            ))
                        })
                    })
                    .test_id("migration.model.current")
                    .text_size(px(12.5))
                    .text_color(|| theme().foreground),
                ),
        )
        .child(
            text(tr("migration.model_select_info"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground)
                .whitespace_normal(),
        )
        .child(
            row()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(label(tr("migration.model_target_label")))
                .child(selector)
                .child(migrate_button)
                .child(
                    text(tr("migration.model_migrate_hint"))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground)
                        .whitespace_normal(),
                ),
        )
        .child(dynamic(move || assistant().with(model_status_and_plan)))
}

fn model_status_and_plan(a: &store::migration::Assistant) -> Vec<AnyElement> {
    let mut items: Vec<AnyElement> = Vec::new();
    if let Some(error) = &a.model_error {
        items.push(
            text(SharedString::from(error.clone()))
                .test_id("migration.model.error")
                .text_size(px(12.5))
                .text_color(|| theme().destructive)
                .whitespace_normal()
                .into_element(),
        );
    }
    if a.model_busy {
        items.push(label(tr("migration.model_busy")).into_element());
    }
    if a.model_applying {
        items.push(label(tr("migration.model_applying")).into_element());
    }
    if let Some(note) = &a.model_note {
        items.push(
            text(SharedString::from(note.clone()))
                .test_id("migration.model.note")
                .text_size(px(12.5))
                .text_color(crate::theme::success)
                .whitespace_normal()
                .into_element(),
        );
    }
    if a.model_loaded && a.model_compatible && a.model_targets.is_empty() && a.model_error.is_none()
    {
        let message = match a.model_hvigor.as_deref().or(a.model_ohpm.as_deref()) {
            Some(version) => {
                nsh_core::t!("migration.model_unsupported_current", version = version)
            }
            None => nsh_core::t!("migration.model_no_targets"),
        };
        items.push(
            text(SharedString::from(message))
                .test_id("migration.model.error")
                .text_size(px(12.5))
                .text_color(|| theme().destructive)
                .whitespace_normal()
                .into_element(),
        );
    }
    if let Some(plan) = &a.model_plan {
        let applicable = plan.changes.iter().any(|change| change.applicable());
        if !applicable && !a.model_applying && a.model_error.is_none() && a.model_note.is_none() {
            items.push(label(tr("migration.model_no_need")).into_element());
        }
        items.push(
            text(tr("migration.model_changes_title"))
                .text_size(px(12.5))
                .text_color(|| theme().foreground)
                .whitespace_normal()
                .into_element(),
        );
        if applicable {
            items.push(
                row()
                    .child(
                        scope_chip(
                            tr("compare.split"),
                            || !assistant().with(|s| s.migrate_unified),
                            || migration::migrate_set_unified(false),
                        )
                        .test_id("migration.model.diff.split"),
                    )
                    .child(
                        scope_chip(
                            tr("compare.unified"),
                            || assistant().with(|s| s.migrate_unified),
                            || migration::migrate_set_unified(true),
                        )
                        .test_id("migration.model.diff.unified"),
                    )
                    .into_element(),
            );
        }
        let root = store::current_project_root();
        let hvigor = model_manifest_change(plan, &root, true);
        let ohpm = model_manifest_change(plan, &root, false);
        items.push(manifest_block(
            "migration.model_hvigor_manifest",
            "migration.model_hvigor_upgrade",
            "migration.model_hvigor_add",
            "hvigor/hvigor-config.json5",
            a.model_hvigor.as_deref(),
            a.model_target.as_deref(),
            hvigor,
            a.migrate_unified,
            "migration.model.hvigor",
            "migration.model.hvigor.diff",
        ));
        items.push(manifest_block(
            "migration.model_ohpm_manifest",
            "migration.model_ohpm_upgrade",
            "migration.model_ohpm_add",
            "oh-package.json5",
            a.model_ohpm.as_deref(),
            a.model_target.as_deref(),
            ohpm,
            a.migrate_unified,
            "migration.model.ohpm",
            "migration.model.ohpm.diff",
        ));
    }
    items
}

fn model_confirm_modal(focus: ElementRef) -> AnyElement {
    let cancel = element_ref();
    nsh_core::element::after_render(move || cancel.focus());
    escape_to(move || {
        migration::migrate_model_cancel_confirm();
        crate::projects::after_render(move || focus.focus());
    });
    let (target, count, files) = assistant().with(|a| {
        let root = store::current_project_root();
        let changes = a
            .model_plan
            .as_ref()
            .map(|plan| {
                plan.changes
                    .iter()
                    .filter(|change| change.applicable())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let files = changes
            .iter()
            .map(|change| {
                change
                    .file
                    .strip_prefix(&root)
                    .unwrap_or(&change.file)
                    .display()
                    .to_string()
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        (
            a.model_target.clone().unwrap_or_default(),
            changes.len(),
            files,
        )
    });
    modal_backdrop(
        tr("migration.model_confirm_title"),
        modal_shell(450.)
            .test_id("migration.model.confirm")
            .child(
                text(tr("migration.model_confirm_title"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.)),
            )
            .child(
                text(tr("migration.model_confirm_warning"))
                    .text_size(px(12.5))
                    .text_color(|| theme().foreground)
                    .whitespace_normal(),
            )
            .child(
                text(SharedString::from(nsh_core::t!(
                    "migration.model_confirm_body",
                    target = target,
                    count = count,
                    files = files.len()
                )))
                .text_size(px(12.5))
                .text_color(|| theme().muted_foreground)
                .whitespace_normal(),
            )
            .child(
                scroll().w_full().max_h(px(100.)).child(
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
                        secondary_button(tr("modals.cancel"), move || {
                            migration::migrate_model_cancel_confirm();
                            crate::projects::after_render(move || focus.focus());
                        })
                        .element_ref(&cancel)
                        .test_id("migration.model.confirm.cancel"),
                    )
                    .child(
                        primary_button(tr("migration.model_migrate"), || {
                            crate::projects::on_project(migration::migrate_model_apply)
                        })
                        .test_id("migration.model.confirm.apply"),
                    ),
            ),
    )
    .into_element()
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

fn operation_row(
    title: impl IntoReactive<SharedString>,
    status: impl Fn() -> (String, bool, bool) + Copy + 'static,
    row_id: &'static str,
    status_id: &'static str,
    action: Option<AnyElement>,
) -> View {
    let mut card = view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .px_2()
        .py_1()
        .rounded(px(4.))
        .bg(|| theme().muted.opacity(0.35))
        .test_id(row_id)
        .child(
            view()
                .flex_1()
                .min_w(px(200.))
                .flex_col()
                .child(
                    text(title)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(move || SharedString::from(status().0))
                        .test_id(status_id)
                        .text_size(px(11.))
                        .text_color(move || {
                            let (_, ready, warning) = status();
                            if warning {
                                theme().destructive
                            } else if ready {
                                crate::theme::success()
                            } else {
                                theme().muted_foreground
                            }
                        })
                        .whitespace_normal(),
                ),
        );
    if let Some(button) = action {
        card = card.child(button);
    }
    card
}

fn model_precheck_status(
    a: &store::migration::Assistant,
    has_project: bool,
) -> (String, bool, bool) {
    if !has_project {
        return (
            nsh_core::t!("migration.precheck_no_project").to_string(),
            false,
            true,
        );
    }
    if !a.model_loaded {
        return (
            nsh_core::t!("migration.precheck_checking").to_string(),
            false,
            false,
        );
    }
    if !a.model_compatible {
        return (
            nsh_core::t!("migration.precheck_incompatible").to_string(),
            false,
            true,
        );
    }
    if let Some(err) = &a.model_error {
        return (err.clone(), false, true);
    }
    if a.model_targets.is_empty() {
        let message = match a.model_hvigor.as_deref().or(a.model_ohpm.as_deref()) {
            Some(version) => nsh_core::t!("migration.model_unsupported_current", version = version),
            None => nsh_core::t!("migration.model_no_targets"),
        };
        return (message, false, true);
    }
    if let Some(plan) = &a.model_plan {
        let changes: Vec<_> = plan.changes.iter().filter(|c| c.applicable()).collect();
        if changes.is_empty() {
            return (
                nsh_core::t!("migration.model_no_need").to_string(),
                true,
                false,
            );
        }
        let files = changes
            .iter()
            .map(|c| c.file.display().to_string())
            .collect::<BTreeSet<_>>()
            .len();
        return (
            nsh_core::t!(
                "migration.precheck_model_ready",
                count = changes.len(),
                files = files
            ),
            true,
            false,
        );
    }
    (
        nsh_core::t!("migration.model_busy").to_string(),
        false,
        false,
    )
}

fn ohpm_precheck_status(
    a: &store::migration::Assistant,
    has_project: bool,
) -> (String, bool, bool) {
    if !has_project {
        return (
            nsh_core::t!("migration.precheck_no_project").to_string(),
            false,
            true,
        );
    }
    if let Some(err) = &a.ohpm_error {
        return (err.clone(), false, true);
    }
    match a.ohpm_needed {
        Some(true) => (
            nsh_core::t!("migration.ohpm_needed").to_string(),
            true,
            false,
        ),
        Some(false) => (
            nsh_core::t!("migration.ohpm_not_needed").to_string(),
            false,
            false,
        ),
        None if a.model_loaded => (
            nsh_core::t!("migration.ohpm_not_needed").to_string(),
            false,
            false,
        ),
        None => (
            nsh_core::t!("migration.precheck_checking").to_string(),
            false,
            false,
        ),
    }
}

fn guided_precheck_status(
    a: &store::migration::Assistant,
    has_project: bool,
) -> (String, bool, bool) {
    if !has_project {
        return (
            nsh_core::t!("migration.precheck_no_project").to_string(),
            false,
            true,
        );
    }
    if a.modules.is_empty() {
        return (
            nsh_core::t!("migration.precheck_no_modules").to_string(),
            false,
            true,
        );
    }
    let selected_modules = a
        .modules
        .iter()
        .filter(|m| !a.excluded.contains(*m))
        .count();
    if selected_modules == 0 {
        return (
            nsh_core::t!("migration.precheck_select_modules").to_string(),
            false,
            true,
        );
    }
    if !a.has_version_pair() {
        return (
            nsh_core::t!("migration.precheck_need_sdk").to_string(),
            false,
            true,
        );
    }
    if a.migrate_categories.is_empty() {
        return (
            nsh_core::t!("migration.precheck_select_categories").to_string(),
            false,
            true,
        );
    }
    (
        nsh_core::t!(
            "migration.precheck_guided_ready",
            modules = selected_modules,
            from = a.from,
            to = a.to
        ),
        true,
        false,
    )
}

fn operations_overview() -> View {
    let incompatible = move || {
        let has_project = !store::current_project_root().as_os_str().is_empty();
        !has_project || assistant().with(|a| a.model_loaded && !a.model_compatible)
    };
    let incompatible_key = move || {
        if store::current_project_root().as_os_str().is_empty() {
            tr("migration.precheck_no_project")()
        } else {
            tr("migration.precheck_incompatible")()
        }
    };
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_1()
        .p_2()
        .rounded(px(6.))
        .border_1()
        .border_color(|| theme().border)
        .test_id("migration.ops.overview")
        .child(
            text(tr("migration.ops_title"))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.5))
                .text_color(|| theme().foreground),
        )
        .child(when(incompatible, move || {
            view()
                .w_full()
                .p_2()
                .rounded(px(4.))
                .border_1()
                .border_color(|| theme().destructive.opacity(0.4))
                .bg(|| theme().destructive.opacity(0.08))
                .test_id("migration.incompatible")
                .child(
                    text(incompatible_key)
                        .text_size(px(12.))
                        .text_color(|| theme().destructive)
                        .whitespace_normal(),
                )
        }))
        .child(operation_row(
            tr("migration.op_model_name"),
            move || {
                let has_project = !store::current_project_root().as_os_str().is_empty();
                assistant().with(|a| model_precheck_status(a, has_project))
            },
            "migration.op.model",
            "migration.op.model.status",
            None,
        ))
        .child(operation_row(
            tr("migration.op_ohpm_name"),
            move || {
                let has_project = !store::current_project_root().as_os_str().is_empty();
                assistant().with(|a| ohpm_precheck_status(a, has_project))
            },
            "migration.op.ohpm",
            "migration.op.ohpm.status",
            Some(
                secondary_button(tr("migration.ohpm_review"), || {
                    crate::projects::on_project(|| {
                        store::transfer::open(store::transfer::Mode::Migrate, None);
                    });
                })
                .test_id("migration.op.ohpm.review")
                .disabled(|| {
                    assistant().with(|s| {
                        s.ohpm_needed != Some(true) || s.model_applying || s.migrate_applying
                    })
                })
                .into_element(),
            ),
        ))
        .child(operation_row(
            tr("migration.op_guided_name"),
            move || {
                let has_project = !store::current_project_root().as_os_str().is_empty();
                assistant().with(|a| guided_precheck_status(a, has_project))
            },
            "migration.op.guided",
            "migration.op.guided.status",
            Some(
                secondary_button(tr("migration.open_api_change"), || {
                    crate::projects::on_project(migration::open);
                })
                .test_id("migration.op.api_change")
                .into_element(),
            ),
        ))
}

fn prepare_step(migrate_focus: ElementRef) -> AnyElement {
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
    let body = view()
        .w_full()
        .flex_col()
        .gap_2()
        .p_3()
        .test_id("migration.prepare")
        .child(operations_overview())
        .child(model_section(migrate_focus))
        .child(label(tr("migration.migrate_hint")))
        .child(label(tr("migration.categories")))
        .child(categories)
        .child(when(
            || assistant().with(|a| a.migrate_error.is_some()),
            || {
                text(|| {
                    SharedString::from(
                        assistant()
                            .with(|a| a.migrate_error.clone())
                            .unwrap_or_default(),
                    )
                })
                .text_size(px(12.5))
                .text_color(|| theme().destructive)
            },
        ))
        .child(when(
            || assistant().with(|a| a.migrate_plan.is_some()),
            || {
                secondary_button(tr("migration.step_review"), || {
                    migration::migrate_set_step(1)
                })
                .test_id("migration.review_open")
            },
        ));
    scroll()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .child(body)
        .into_element()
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

fn confirm_modal(panel: ElementRef) -> AnyElement {
    let cancel = element_ref();
    nsh_core::element::after_render(move || cancel.focus());
    escape_to(move || {
        migration::migrate_cancel_confirm();
        crate::projects::after_render(move || panel.focus());
    });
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
                        secondary_button(tr("modals.cancel"), move || {
                            migration::migrate_cancel_confirm();
                            crate::projects::after_render(move || panel.focus());
                        })
                        .element_ref(&cancel)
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
    let model_focus = element_ref();
    let panel = element_ref();
    let focused = signal(false);
    panel.on_focus_in(move || focused.set(true));
    panel.on_focus_out(move || focused.set(false));
    crate::projects::local::<SettingsReturn>().set(SettingsReturn(Some(panel)));
    nsh_core::element::after_render(move || panel.focus());
    effect(move || {
        if focused.get()
            && !crate::modals::is_open()
            && !assistant().with(|a| a.model_confirm || a.migrate_confirm || a.settings)
        {
            crate::modals::dismiss_on_escape(|| {
                migration::close_migrate();
                crate::projects::after_render(|| {
                    crate::plugins::EditorTarget::active().focus_source();
                });
            });
        }
    });
    view()
        .size_full()
        .min_h(px(0.))
        .flex_col()
        .focusable(true)
        .element_ref(&panel)
        .test_id("migration.migrate.panel")
        .child(
            super::tool_header()
                .child(super::panel_title(BottomTab::MigrateAssistant))
                .child(view().flex_1())
                .child(
                    icon_menu(Lucide::EllipsisVertical, "migration.migrate_options", 26.)
                        .child(super::maximize_menu_item(false))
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
                return vec![prepare_step(model_focus)];
            }
            if assistant().with(|a| a.migrate_step) == 1 {
                return vec![review_step(collapsed)];
            }
            vec![report_step()]
        }))
        .child(dynamic(move || {
            if assistant().with(|a| a.model_confirm) {
                vec![model_confirm_modal(model_focus)]
            } else if assistant().with(|a| a.migrate_confirm) {
                vec![confirm_modal(panel)]
            } else {
                Vec::new()
            }
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{app_services, set_app_services};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreError, CoreResult, LogRecordLevel, OutlineSymbol, ProjectInfo,
        ProjectService, ProjectTreeItem, RecentProjectRecord, ResourceEntry, ToolchainSettings,
        migration::{
            MigrationApplyReport, MigrationModelVersions, MigrationPlan, MigrationPlanRequest,
        },
    };
    use std::{
        collections::BTreeMap,
        path::{Path as StdPath, PathBuf},
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
    };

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

    #[derive(Default)]
    struct MockModelState {
        hvigor: String,
        ohpm: String,
        files: BTreeMap<PathBuf, String>,
        missing_manifests: bool,
        needs_ohpm: bool,
        modules: Vec<open_deveco_core::ModuleInfo>,
        products: Vec<open_deveco_core::ProductInfo>,
    }

    struct ModelMock {
        root: PathBuf,
        model: Mutex<MockModelState>,
        plan_calls: AtomicUsize,
        apply_calls: AtomicUsize,
        transfer_apply_calls: AtomicUsize,
        fail_apply: AtomicBool,
    }

    impl ModelMock {
        fn new() -> Self {
            let root = PathBuf::from("/workspace");
            let mut files = BTreeMap::new();
            files.insert(
                root.join("hvigor/hvigor-config.json5"),
                "{ // hv\nmodelVersion:'4.0.0', dependencies:{} }\n".into(),
            );
            files.insert(
                root.join("oh-package.json5"),
                "{ // ohpm\nmodelVersion:'5.0.0', dependencies:{} }\n".into(),
            );
            Self {
                root,
                model: Mutex::new(MockModelState {
                    hvigor: "4.0.0".into(),
                    ohpm: "5.0.0".into(),
                    files,
                    ..Default::default()
                }),
                plan_calls: AtomicUsize::new(0),
                apply_calls: AtomicUsize::new(0),
                transfer_apply_calls: AtomicUsize::new(0),
                fail_apply: AtomicBool::new(false),
            }
        }
        fn incompatible() -> Self {
            let s = Self::new();
            let mut m = s.model.lock().unwrap();
            m.missing_manifests = true;
            m.hvigor.clear();
            m.ohpm.clear();
            m.files.clear();
            drop(m);
            s
        }
        fn legacy_ohpm() -> Self {
            let s = Self::new();
            let root = s.root.clone();
            let mut m = s.model.lock().unwrap();
            m.needs_ohpm = true;
            m.modules = vec![open_deveco_core::ModuleInfo {
                name: "entry".into(),
                root: root.join("entry"),
                kind: open_deveco_core::ModuleKind::Entry,
                targets: Vec::new(),
                abilities: Vec::new(),
                device_types: Vec::new(),
            }];
            m.products = vec![open_deveco_core::ProductInfo {
                name: "default".into(),
                compile_sdk_version: Some("26".into()),
                compatible_sdk_version: Some("12".into()),
                ..Default::default()
            }];
            drop(m);
            s
        }
        fn content(&self, relative: &str) -> String {
            self.model
                .lock()
                .unwrap()
                .files
                .get(&self.root.join(relative))
                .cloned()
                .unwrap_or_default()
        }
    }

    fn mock_target(text: &str) -> String {
        text.split("modelVersion:'")
            .nth(1)
            .and_then(|rest| rest.split('\'').next())
            .unwrap_or_default()
            .to_owned()
    }

    impl ProjectService for ModelMock {
        fn name(&self) -> &'static str {
            "model-migration-mock"
        }
        fn detect_project(&self, root: &StdPath) -> CoreResult<ProjectInfo> {
            let model = self.model.lock().unwrap();
            Ok(ProjectInfo {
                arkui_x: None,
                name: "ModelMigration".into(),
                root: if root.as_os_str().is_empty() {
                    self.root.clone()
                } else {
                    root.to_path_buf()
                },
                bundle_name: None,
                modules: model.modules.clone(),
                products: model.products.clone(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
            Ok(())
        }
        fn list_project_files(&self, _: &StdPath) -> CoreResult<Vec<ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, path: &StdPath) -> CoreResult<String> {
            Ok(self
                .model
                .lock()
                .unwrap()
                .files
                .get(path)
                .cloned()
                .unwrap_or_default())
        }
        fn write_project_file(&self, path: &StdPath, content: &str) -> CoreResult<()> {
            self.model
                .lock()
                .unwrap()
                .files
                .insert(path.to_path_buf(), content.to_owned());
            Ok(())
        }
        fn rename_project_file(&self, _: &StdPath, _: &StdPath) -> CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(&self, _: &StdPath, _: &StdPath, _: bool) -> CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &StdPath, _: &StdPath) -> CoreResult<()> {
            Ok(())
        }
        fn index_resources(&self, _: &StdPath) -> CoreResult<Vec<ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(&self, _: &StdPath, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn watch_workspace(&self, _: &StdPath) -> CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(&self, _: &StdPath, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn migration_model_versions(&self, _root: &StdPath) -> CoreResult<MigrationModelVersions> {
            let model = self.model.lock().unwrap();
            if model.missing_manifests {
                return Ok(MigrationModelVersions {
                    hvigor: None,
                    ohpm: None,
                    targets: open_deveco_core::migration::model_version_targets([]),
                });
            }
            Ok(MigrationModelVersions {
                hvigor: Some(model.hvigor.clone()),
                ohpm: Some(model.ohpm.clone()),
                targets: open_deveco_core::migration::model_version_targets([
                    model.hvigor.as_str(),
                    model.ohpm.as_str(),
                ]),
            })
        }
        fn needs_ohpm_migration(&self, _root: &StdPath) -> CoreResult<bool> {
            Ok(self.model.lock().unwrap().needs_ohpm)
        }
        fn review_transfer(
            &self,
            _root: &StdPath,
            request: &open_deveco_core::transfer::ProjectTransfer,
            _cancel: &AtomicBool,
        ) -> CoreResult<open_deveco_core::transfer::TransferReview> {
            Ok(open_deveco_core::transfer::TransferReview {
                request: request.clone(),
                revision: String::new(),
                files: vec![
                    self.root.join("package.json"),
                    self.root.join("oh-package.json5"),
                ],
                conflicts: Vec::new(),
                capabilities: Vec::new(),
                archived_outputs: Vec::new(),
                backup: None,
                install_dependencies: true,
                module_name: None,
            })
        }
        fn apply_transfer(
            &self,
            _root: &StdPath,
            _review: &open_deveco_core::transfer::TransferReview,
            _choices: &[open_deveco_core::transfer::TransferChoice],
            _cancel: &AtomicBool,
        ) -> CoreResult<open_deveco_core::transfer::TransferReport> {
            self.transfer_apply_calls.fetch_add(1, Ordering::SeqCst);
            Ok(open_deveco_core::transfer::TransferReport {
                files: vec![self.root.join("oh-package.json5")],
                backup: None,
                install_dependencies: false,
            })
        }
        fn plan_migration(&self, req: &MigrationPlanRequest) -> CoreResult<MigrationPlan> {
            self.plan_calls.fetch_add(1, Ordering::SeqCst);
            let target = req.to_model_version.trim().to_owned();
            if open_deveco_core::migration::supported_model_version(&target).is_none() {
                return Err(CoreError::InvalidInput(format!(
                    "Unsupported modelVersion target: {target}"
                )));
            }
            let model = self.model.lock().unwrap();
            let mut changes = Vec::new();
            let mut push = |relative: &str, current: &str, hvigor: bool, detail: String| {
                if open_deveco_core::migration::compare_model_versions(current, &target)
                    != std::cmp::Ordering::Less
                {
                    return;
                }
                let file = self.root.join(relative);
                let before = model.files.get(&file).cloned().unwrap_or_default();
                let after = before.replace(
                    &format!("modelVersion:'{current}'"),
                    &format!("modelVersion:'{target}'"),
                );
                changes.push(MigrationChange {
                    id: format!("configuration:{relative}"),
                    category: MigrationCategory::Configuration,
                    severity: DiagnosticSeverity::Warning,
                    module: ".".into(),
                    title: if hvigor {
                        "Upgrade hvigor modelVersion".into()
                    } else {
                        "Upgrade ohpm modelVersion".into()
                    },
                    detail,
                    file,
                    line: 1,
                    column: 1,
                    before,
                    after,
                    symbol: "modelVersion".into(),
                    code: Some(
                        if hvigor {
                            "ohos-hvigor-model"
                        } else {
                            "ohos-ohpm-model"
                        }
                        .into(),
                    ),
                    manual: false,
                });
            };
            push(
                "hvigor/hvigor-config.json5",
                &model.hvigor,
                true,
                format!(
                    "Upgrade hvigor modelVersion from {} to {target}.",
                    model.hvigor
                ),
            );
            push(
                "oh-package.json5",
                &model.ohpm,
                false,
                format!("Upgrade ohpm modelVersion from {} to {target}.", model.ohpm),
            );
            drop(push);
            let files = changes
                .iter()
                .map(|change| change.file.clone())
                .collect::<BTreeSet<_>>()
                .len();
            Ok(MigrationPlan {
                files,
                changes,
                notes: Vec::new(),
            })
        }
        fn apply_migration(
            &self,
            _root: &StdPath,
            changes: &[MigrationChange],
        ) -> CoreResult<MigrationApplyReport> {
            self.apply_calls.fetch_add(1, Ordering::SeqCst);
            if self.fail_apply.load(Ordering::SeqCst) {
                return Err(CoreError::ProcessFailed("simulated write failure".into()));
            }
            let mut model = self.model.lock().unwrap();
            for change in changes {
                if model.files.get(&change.file).map(String::as_str) != Some(change.before.as_str())
                {
                    return Err(CoreError::InvalidInput(format!(
                        "File changed since preview: {}",
                        change.file.display()
                    )));
                }
            }
            for change in changes {
                model
                    .files
                    .insert(change.file.clone(), change.after.clone());
                let target = mock_target(&change.after);
                if change.file.ends_with("hvigor-config.json5") {
                    model.hvigor = target;
                } else if change.file.ends_with("oh-package.json5") {
                    model.ohpm = target;
                }
            }
            Ok(MigrationApplyReport {
                applied: changes.iter().map(|change| change.id.clone()).collect(),
                files: changes.iter().map(|change| change.file.clone()).collect(),
            })
        }
    }

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    fn install(mock: Arc<ModelMock>) -> Restore {
        let old = app_services();
        set_app_services(AppServices {
            project: mock,
            ..old.clone()
        });
        Restore(old)
    }

    fn setup_model(mock: &ModelMock) {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        store::seed_project_context(mock.root.clone(), "ModelMigration", Vec::new());
        assistant().set(store::migration::Assistant::default());
    }

    #[component]
    fn ModelHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        if !assistant().with_untracked(|a| a.migrate_visible) {
            setup_model(&ModelMock::new());
            store::migration::open_migrate();
        }
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .test_id("model-bad-target")
                    .on_press(|| migration::migrate_model_set_target("9.9.9".into()))
                    .child(text("Bad target")),
            )
            .child(migrate_panel())
    }

    #[component]
    fn DirtyModelHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        if !assistant().with_untracked(|a| a.migrate_visible) {
            setup_model(&ModelMock::new());
            store::seed_dirty_project_file("oh-package.json5");
            store::migration::open_migrate();
        }
        view().size_full().flex_col().child(migrate_panel())
    }

    #[component]
    fn ShortcutModelHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        if !assistant().with_untracked(|a| a.migrate_visible) {
            setup_model(&ModelMock::new());
        }
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(when(store::migration::migrate_visible, migrate_panel))
    }

    #[test]
    fn model_migration_previews_both_manifests_updates_target_and_cancels_without_writing()
    -> Result<(), String> {
        let mock = Arc::new(ModelMock::new());
        let _restore = install(mock.clone());
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ModelHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1150.), px(720.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:migration.model.section")?;
        app.wait_for("Current version: Hvigor 4.0.0 · OHPM 5.0.0")?;
        app.wait_for("id:migration.model.hvigor.diff")?;
        app.wait_for("id:migration.model.ohpm.diff")?;
        app.press("id:migration.model.target")?;
        app.wait_for("id:migration.model.target.6.1.1")?;
        app.press("id:migration.model.target.6.1.1")?;
        app.wait_for("Upgrade hvigor modelVersion from 4.0.0 to 6.1.1.")?;
        app.wait_for("Upgrade ohpm modelVersion from 5.0.0 to 6.1.1.")?;
        assert!(mock.content("hvigor/hvigor-config.json5").contains("4.0.0"));
        assert!(mock.content("oh-package.json5").contains("5.0.0"));
        assert_eq!(mock.apply_calls.load(Ordering::SeqCst), 0);
        // Changing the destination only refreshed the preview.
        assert!(mock.plan_calls.load(Ordering::SeqCst) >= 2);
        app.press("id:migration.model.migrate")?;
        app.wait_for("id:migration.model.confirm")?;
        app.wait_for("text:/To avoid data loss/")?;
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:migration.model.confirm",
            std::time::Duration::from_secs(1),
        )?;
        assert_eq!(mock.apply_calls.load(Ordering::SeqCst), 0);
        assert!(mock.content("hvigor/hvigor-config.json5").contains("4.0.0"));
        app.press("id:migration.model.migrate")?;
        app.wait_for("id:migration.model.confirm")?;
        app.press("id:migration.model.confirm.cancel")?;
        app.wait_for_gone(
            "id:migration.model.confirm",
            std::time::Duration::from_secs(1),
        )?;
        assert_eq!(mock.apply_calls.load(Ordering::SeqCst), 0);
        app.press("id:migration.model.migrate")?;
        app.wait_for("id:migration.model.confirm")?;
        app.press("id:migration.model.confirm.apply")?;
        app.wait_for("Applied changes to 2 file(s).")?;
        assert_eq!(mock.apply_calls.load(Ordering::SeqCst), 1);
        assert!(mock.content("hvigor/hvigor-config.json5").contains("6.1.1"));
        assert!(mock.content("oh-package.json5").contains("6.1.1"));
        app.wait_for("Current version: Hvigor 6.1.1 · OHPM 6.1.1")?;
        app.wait_for("No changes for hvigor/hvigor-config.json5.")?;
        // Unsupported target selection is rejected explicitly.
        app.press("id:model-bad-target")?;
        app.wait_for("Unsupported modelVersion target: 9.9.9")?;
        // A manifest failure after confirmation keeps both files unchanged.
        app.press("id:migration.model.target")?;
        app.wait_for("id:migration.model.target.26.0.0")?;
        app.press("id:migration.model.target.26.0.0")?;
        app.wait_for("Upgrade hvigor modelVersion from 6.1.1 to 26.0.0.")?;
        mock.fail_apply.store(true, Ordering::SeqCst);
        app.press("id:migration.model.migrate")?;
        app.wait_for("id:migration.model.confirm")?;
        app.press("id:migration.model.confirm.apply")?;
        app.wait_for("text:/simulated write failure/")?;
        assert!(mock.content("hvigor/hvigor-config.json5").contains("6.1.1"));
        assert!(mock.content("oh-package.json5").contains("6.1.1"));
        Ok(())
    }

    #[test]
    fn model_migration_blocks_when_a_manifest_has_unsaved_edits() -> Result<(), String> {
        let mock = Arc::new(ModelMock::new());
        let _restore = install(mock.clone());
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<DirtyModelHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1150.), px(720.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:migration.model.hvigor.diff")?;
        app.press("id:migration.model.migrate")?;
        app.wait_for("id:migration.model.confirm")?;
        app.press("id:migration.model.confirm.apply")?;
        app.wait_for("Save or close unsaved changes before migrating: oh-package.json5")?;
        assert_eq!(mock.apply_calls.load(Ordering::SeqCst), 0);
        assert!(mock.content("oh-package.json5").contains("5.0.0"));
        Ok(())
    }

    #[test]
    fn model_migration_reports_unsupported_current_version_and_disables_migrate()
    -> Result<(), String> {
        let mock = Arc::new(ModelMock::new());
        mock.model.lock().unwrap().hvigor = "99.0.0".into();
        let _restore = install(mock);
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ModelHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1150.), px(720.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Current modelVersion 99.0.0 is not supported.")?;
        assert!(!app.screen().enabled("id:migration.model.migrate")?);
        Ok(())
    }

    #[test]
    fn keyboard_shortcut_opens_migrate_assistant_and_escape_cancels_without_writing()
    -> Result<(), String> {
        let mock = Arc::new(ModelMock::new());
        let _restore = install(mock.clone());
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ShortcutModelHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1150.), px(720.));
        let mut app = Headless::start(config).unwrap();
        app.first_render()?;
        assert!(!app.screen().shows("id:migration.model.section"));
        app.press_key("ctrl+alt+shift+m")?;
        app.wait_for("id:migration.model.section")?;
        app.wait_for("id:migration.model.hvigor.diff")?;
        app.press("id:migration.model.migrate")?;
        app.wait_for("id:migration.model.confirm")?;
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:migration.model.confirm",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("id:migration.model.section")?;
        assert_eq!(mock.apply_calls.load(Ordering::SeqCst), 0);
        assert!(mock.content("oh-package.json5").contains("5.0.0"));
        Ok(())
    }

    struct LspLevelsStub;
    impl open_deveco_core::LspService for LspLevelsStub {
        fn name(&self) -> &'static str {
            "lsp-stub"
        }
        fn open_document(
            &self,
            _: &StdPath,
            _: open_deveco_core::LanguageId,
            _: &str,
        ) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &StdPath, text: &str) -> CoreResult<String> {
            Ok(text.into())
        }
        fn lint_document(
            &self,
            _: &StdPath,
            _: &str,
        ) -> CoreResult<Vec<open_deveco_core::Diagnostic>> {
            Ok(Vec::new())
        }
        fn api_versions(&self) -> Vec<(u32, String)> {
            vec![(12, "API 12".into()), (26, "API 26".into())]
        }
    }

    #[component]
    fn NoProjectPrecheckHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .test_id("open-no-project")
                    .on_press(|| {
                        crate::store::seed_project_context(PathBuf::new(), "", Vec::new());
                        assistant().set(store::migration::Assistant::default());
                        store::dock::Tool::Bottom(BottomTab::MigrateAssistant).toggle();
                    })
                    .child(text("Open No Project")),
            )
            .child(text(|| {
                format!(
                    "Vis {} {}",
                    store::migration::migrate_visible(),
                    store::migration::visible()
                )
            }))
            .child(when(store::migration::migrate_visible, migrate_panel))
    }

    #[component]
    fn IncompatiblePrecheckHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .test_id("open-incompatible")
                    .on_press(|| {
                        store::seed_project_context(
                            PathBuf::from("/workspace"),
                            "PlainRust",
                            Vec::new(),
                        );
                        assistant().set(store::migration::Assistant::default());
                        store::dock::Tool::Bottom(BottomTab::MigrateAssistant).toggle();
                    })
                    .child(text("Open Incompatible")),
            )
            .child(text(|| {
                format!(
                    "Vis {} {}",
                    store::migration::migrate_visible(),
                    store::migration::visible()
                )
            }))
            .child(when(store::migration::migrate_visible, migrate_panel))
    }

    #[component]
    fn UnifiedOperationsHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .test_id("open-unified")
                    .on_press(|| {
                        let root = PathBuf::from("/workspace");
                        let modules = vec![open_deveco_core::ModuleInfo {
                            name: "entry".into(),
                            root: root.join("entry"),
                            kind: open_deveco_core::ModuleKind::Entry,
                            targets: Vec::new(),
                            abilities: Vec::new(),
                            device_types: Vec::new(),
                        }];
                        store::seed_plugin_editor();
                        store::seed_project_context(root, "UnifiedProject", modules);
                        assistant().set(store::migration::Assistant::default());
                        store::dock::Tool::Bottom(BottomTab::MigrateAssistant).toggle();
                    })
                    .child(text("Open Unified")),
            )
            .child(text(|| {
                format!(
                    "Vis {} {} {}",
                    store::migration::migrate_visible(),
                    store::migration::visible(),
                    store::transfer::is_open()
                )
            }))
            .child(when(store::migration::migrate_visible, || {
                view()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .child(migrate_panel())
            }))
            .child(when(store::migration::visible, || {
                view().w_full().flex_1().min_h(px(0.)).child(panel())
            }))
            .child(crate::windows::transfer::window())
    }

    #[test]
    fn incompatible_project_explains_conditions_without_mutating_files() -> Result<(), String> {
        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let mock = Arc::new(ModelMock::incompatible());
            let _restore = install(mock.clone());
            let mut no_proj_cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                NoProjectPrecheckHarness,
            >());
            no_proj_cfg.environment.os = nsh_core::platform::Os::MacOs;
            no_proj_cfg.environment.color_scheme = scheme;
            no_proj_cfg.viewport = nsh_engine::Size::new(px(1150.), px(780.));
            let mut app = Headless::start(no_proj_cfg).unwrap();
            app.wait_for("id:open-no-project")?;
            app.press("id:open-no-project")?;
            app.wait_for("id:migration.ops.overview")?;
            app.wait_for("id:migration.incompatible")?;
            app.wait_for(
                "id:migration.incompatible >> text:/Open a HarmonyOS project workspace to inspect migration prechecks/",
            )?;
            app.wait_for("Vis true false")?;
            assert!(!app.screen().enabled("id:migration.model.migrate")?);
            assert!(!app.screen().enabled("id:migration.op.ohpm.review")?);
            assert!(!app.screen().enabled("id:migration.migrate.start")?);
            assert_eq!(mock.plan_calls.load(Ordering::SeqCst), 0);
            assert_eq!(mock.apply_calls.load(Ordering::SeqCst), 0);

            let mut incompat_cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                IncompatiblePrecheckHarness,
            >());
            incompat_cfg.environment.os = nsh_core::platform::Os::MacOs;
            incompat_cfg.environment.color_scheme = scheme;
            incompat_cfg.viewport = nsh_engine::Size::new(px(1150.), px(780.));
            let mut app = Headless::start(incompat_cfg).unwrap();
            app.wait_for("id:open-incompatible")?;
            app.press("id:open-incompatible")?;
            app.wait_for("id:migration.ops.overview")?;
            app.wait_for("id:migration.incompatible")?;
            app.wait_for(
                "text:/Project does not meet migration prerequisites: open a workspace with/",
            )?;
            app.wait_for("id:migration.op.ohpm >> text:/Not applicable/")?;
            app.wait_for("id:migration.op.guided >> text:/No workspace modules/")?;
            app.wait_for("Vis true false")?;
            assert!(!app.screen().enabled("id:migration.model.migrate")?);
            assert!(!app.screen().enabled("id:migration.op.ohpm.review")?);
            assert!(!app.screen().enabled("id:migration.migrate.start")?);
            assert_eq!(mock.plan_calls.load(Ordering::SeqCst), 0);
            assert_eq!(mock.apply_calls.load(Ordering::SeqCst), 0);
        }
        Ok(())
    }

    #[test]
    fn migrate_assistant_unifies_model_and_ohpm_previews_scope_and_keeps_api_change_separate()
    -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let mock = Arc::new(ModelMock::legacy_ohpm());
            let old = app_services();
            set_app_services(AppServices {
                project: mock.clone(),
                lsp: Arc::new(LspLevelsStub),
                ..old.clone()
            });
            let _restore = Restore(old);
            let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                UnifiedOperationsHarness,
            >());
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(1150.), px(860.));
            let mut app = Headless::start(config).unwrap();

            // 1. Toggle via Dock/More Tool Windows path initializes prechecks with zero writes and keeps API Change Assistant closed.
            app.wait_for("id:open-unified")?;
            app.press("id:open-unified")?;
            app.wait_for("id:migration.ops.overview")?;
            app.wait_for(
                "id:migration.op.model >> Ready — 2 change(s) across 2 manifest file(s) previewed.",
            )?;
            app.wait_for("id:migration.op.ohpm >> text:/Legacy package.json manifests detected/")?;
            app.wait_for(
                "id:migration.op.guided >> Ready — 1 module(s) scoped from API 12 to API 26.",
            )?;
            app.wait_for("Vis true false false")?;
            assert!(app.screen().enabled("id:migration.op.ohpm.review")?);
            assert_eq!(mock.apply_calls.load(Ordering::SeqCst), 0);
            assert_eq!(mock.transfer_apply_calls.load(Ordering::SeqCst), 0);

            // 2. OHPM Migration review opens without applying and cancels cleanly.
            app.press("id:migration.op.ohpm.review")?;
            app.wait_for("Vis true false true")?;
            app.wait_for("text:/package.json/")?;
            app.press("Cancel")?;
            app.wait_for("Vis true false false")?;
            assert_eq!(mock.transfer_apply_calls.load(Ordering::SeqCst), 0);

            // 3. Model confirmation modal lists exact affected file scope before apply, and Escape cancels without mutation.
            app.press("id:migration.model.migrate")?;
            app.wait_for("id:migration.model.confirm")?;
            app.wait_for("id:migration.model.confirm >> text:/hvigor\\/hvigor-config\\.json5/")?;
            app.wait_for("id:migration.model.confirm >> text:/oh-package\\.json5/")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:migration.model.confirm", timeout)?;
            assert_eq!(mock.apply_calls.load(Ordering::SeqCst), 0);
            assert!(mock.content("oh-package.json5").contains("5.0.0"));

            // 4. Second Escape inside Migrate Assistant closes it cleanly, and ctrl+alt+shift+m reopens it.
            app.press_key("escape")?;
            app.wait_for_gone("id:migration.migrate.panel", timeout)?;
            app.wait_for("Vis false false false")?;
            app.press_key("ctrl+alt+shift+m")?;
            app.wait_for("id:migration.migrate.panel")?;
            app.wait_for("Vis true false false")?;

            // 5. Opening independent API Change Assistant works without erasing Migrate Assistant state.
            app.press("id:migration.op.api_change")?;
            app.wait_for("id:migration.panel")?;
            app.wait_for("Vis true true false")?;
        }
        Ok(())
    }

    #[component]
    fn SettingsAndConfirmHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .test_id("seed-step1-review")
                    .on_press(|| {
                        store::seed_plugin_editor();
                        let root = PathBuf::from("/workspace");
                        store::seed_project_context(root.clone(), "ModalFocus", Vec::new());
                        let cfg = change(
                            "cfg",
                            MigrationCategory::Configuration,
                            DiagnosticSeverity::Warning,
                            false,
                        );
                        assistant().update(|a| {
                            a.migrate_visible = true;
                            a.levels.insert(12, "API 12".into());
                            a.levels.insert(26, "API 26".into());
                            a.from = 12;
                            a.to = 26;
                            a.modules = vec!["entry".into()];
                            a.migrate_categories = MigrationCategory::ALL.into_iter().collect();
                            a.migrate_step = 1;
                            a.migrate_plan = Some(Arc::new(MigrationPlan {
                                files: 1,
                                changes: vec![cfg.clone()],
                                notes: Vec::new(),
                            }));
                            a.migrate_selected.insert(cfg.id);
                        });
                    })
                    .child(text("Seed Step1")),
            )
            .child(when(store::migration::migrate_visible, migrate_panel))
            .child(when(store::migration::settings_open, settings))
    }

    #[test]
    fn settings_and_confirm_modals_restore_focus_so_escape_closes_migrate_assistant()
    -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let _restore = install(Arc::new(ModelMock::new()));
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            SettingsAndConfirmHarness,
        >());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1150.), px(780.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:seed-step1-review")?;
        app.press("id:seed-step1-review")?;
        app.wait_for("id:migration.migrate.panel")?;

        // Opening Settings focuses migration.memory; Escape closes Settings and restores panel focus so next Escape closes Migrate Assistant.
        app.press("id:migration.migrate.settings")?;
        app.wait_for("id:migration.dialog")?;
        app.wait_for("id:migration.memory")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:migration.dialog", timeout)?;
        app.wait_for("id:migration.migrate.panel")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:migration.migrate.panel", timeout)?;

        // Opening step-1 confirm_modal and cancelling with Escape also restores panel focus cleanly.
        app.press("id:seed-step1-review")?;
        app.wait_for("id:migration.migrate.panel")?;
        app.press("id:migration.apply")?;
        app.wait_for("id:migration.confirm")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:migration.confirm", timeout)?;
        app.wait_for("id:migration.migrate.panel")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:migration.migrate.panel", timeout)?;
        Ok(())
    }

    #[test]
    fn manifest_files_without_model_version_still_pass_compatibility_precheck() -> Result<(), String>
    {
        let mock = Arc::new(ModelMock::incompatible());
        let _restore = install(mock.clone());

        #[component]
        fn UndeclaredManifestHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            crate::workbench::bind(false);
            let dir = std::rc::Rc::new(tempfile::tempdir().unwrap());
            let _ = std::fs::create_dir_all(dir.path().join("hvigor"));
            let _ = std::fs::write(
                dir.path().join("hvigor/hvigor-config.json5"),
                "{ dependencies: {} }\n",
            );
            view()
                .size_full()
                .flex_col()
                .child(
                    button()
                        .test_id("open-undeclared")
                        .on_press(move || {
                            store::seed_project_context(
                                dir.path().to_path_buf(),
                                "UndeclaredManifest",
                                Vec::new(),
                            );
                            assistant().set(store::migration::Assistant::default());
                            store::dock::Tool::Bottom(BottomTab::MigrateAssistant).toggle();
                        })
                        .child(text("Open Undeclared")),
                )
                .child(text(|| {
                    assistant().with(|a| {
                        format!(
                            "Loaded {} Compat {} Error {}",
                            a.model_loaded,
                            a.model_compatible,
                            a.model_error.is_some()
                        )
                    })
                }))
                .child(when(store::migration::migrate_visible, migrate_panel))
        }

        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            UndeclaredManifestHarness,
        >());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1150.), px(780.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:open-undeclared")?;
        app.press("id:open-undeclared")?;
        app.wait_for("Loaded true Compat true Error false")?;
        app.wait_for("id:migration.ops.overview")?;
        app.wait_for("id:migration.model.target >> 26.0.0")?;
        assert!(app.screen().enabled("id:migration.model.target")?);
        assert_eq!(app.screen().count("id:migration.incompatible")?, 0);
        assert_eq!(mock.apply_calls.load(Ordering::SeqCst), 0);
        Ok(())
    }
}
