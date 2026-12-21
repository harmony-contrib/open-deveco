//! Tools → API Change Assistant.
use crate::{
    controls::{
        button, icon_button, icon_menu, icon_menu_check_action, lucide_icon, menu_action,
        modal_backdrop, modal_shell, popup_menu, primary_button, secondary_button, text_field,
    },
    i18n::tr,
    icons::Lucide,
    store::{
        self, BottomTab,
        migration::{self, assistant},
    },
};
use nsh_base::theme;
use nsh_core::prelude::*;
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
