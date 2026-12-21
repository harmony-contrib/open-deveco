//! File menu, project tree and per-workspace asset review.
mod pcid;
mod scope;
#[cfg(test)]
mod tests;
use crate::{
    controls::{
        context_menu_action, context_submenu, field_frame, item_background, lucide_icon,
        menu_action, popup_menu, primary_button, secondary_button, select_trigger, state_checkbox,
        text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    modals::dialogs::{dialog_footer, dialog_surface},
    store::{
        self,
        transfer::{self, Mode, advance, change, close, draft, pick, review},
    },
};
use nsh_base::{button, theme};
use nsh_core::{desktop::WindowKind, prelude::*};

pub(crate) fn entry(mode: Mode, dir: Option<String>) -> AnyElement {
    context_menu_action(
        None,
        tr(mode.key()),
        None,
        || false,
        move || transfer::open(mode, dir.as_deref()),
    )
    .into_element()
}
pub(crate) fn imports(dir: Option<String>) -> AnyElement {
    context_submenu(
        None,
        tr("transfer.import"),
        Mode::IMPORTS.map(|m| entry(m, dir.clone())),
    )
    .into_element()
}

fn review_window(id: &'static str, size: (f32, f32), large: bool) -> impl IntoElement {
    super::tool_window(
        id,
        WindowKind::Dialog,
        size,
        || draft().with(|d| tr_string(d.mode.key())()),
        move || {
            draft().with(|d| {
                d.show_review_window() && matches!(d.mode, Mode::Pcid | Mode::Scope) == large
            })
        },
        |open| {
            if !open {
                close()
            }
        },
        || content(draft().with_untracked(|d| d.mode)),
    )
}
pub(crate) fn window() -> impl IntoElement {
    review_window("open-deveco-transfer", (640., 420.), false)
}
pub(crate) fn conflict_window() -> impl IntoElement {
    review_window("open-deveco-transfer-details", (996., 730.), true)
}

fn title(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(14.))
}
fn busy() -> bool {
    draft().with(|d| d.busy)
}
fn option(
    label: impl Fn() -> SharedString + Clone + 'static,
    checked: impl Fn() -> bool + 'static,
    set: impl Fn(bool) + 'static,
) -> impl IntoElement {
    state_checkbox(
        label,
        move || {
            if checked() {
                nsh_core::Checked::True
            } else {
                nsh_core::Checked::False
            }
        },
        busy,
        set,
    )
}
fn module_picker() -> impl IntoElement {
    let modules = draft().with_untracked(|d| {
        d.context
            .iter()
            .flat_map(|p| p.modules.iter().map(|m| m.name.clone()))
            .collect::<Vec<_>>()
    });
    popup_menu()
        .trigger(
            select_trigger()
                .w_full()
                .disabled({
                    let empty = modules.is_empty();
                    move || busy() || empty
                })
                .child(
                    text(|| draft().with(|d| d.modules.join(", ")))
                        .flex_1()
                        .truncate(),
                )
                .child(lucide_icon(Lucide::ChevronDown, 14., || {
                    color(theme().muted_foreground)
                })),
        )
        .children(modules.into_iter().map(|name| {
            menu_action(name.clone(), move || {
                change(|d| d.modules = vec![name.clone()]);
                review();
            })
            .disabled(busy)
            .into_element()
        }))
}
fn file_list() -> impl IntoElement {
    dynamic(|| {
        draft().with(|d| {
            let Some(plan) = &d.review else {
                return view().into_element();
            };
            let Some(root) = d.context.as_ref().map(|context| &context.root) else {
                return view().into_element();
            };
            scroll()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(
                    view()
                        .flex_col()
                        .w_full()
                        .gap_1()
                        .children(plan.files.iter().map(|p| {
                            let path = p.strip_prefix(root).unwrap_or(p).display().to_string();
                            text(path).text_size(px(12.)).truncate().into_element()
                        })),
                )
                .into_element()
        })
    })
}

fn source(mode: Mode) -> View {
    let mut body = view().w_full().flex_col().flex_1().min_h(px(0.)).gap_2();
    if mode == Mode::Migrate {
        return body
            .child(text(tr("transfer.migration_notice")))
            .child(
                text(|| {
                    draft().with(|d| {
                        d.review
                            .as_ref()
                            .and_then(|p| p.backup.as_ref())
                            .map(|p| p.display().to_string())
                            .unwrap_or_default()
                    })
                })
                .font_weight(FontWeight::MEDIUM),
            )
            .child(file_list());
    }
    if mode == Mode::ExportModule {
        body = body.child(title("transfer.modules")).child(module_picker());
    }
    body = body.child(
        view()
            .flex_row()
            .items_center()
            .w_full()
            .gap_2()
            .child(
                field_frame().flex_1().child(
                    text(|| {
                        draft().with(|d| {
                            d.paths
                                .first()
                                .map(|p| p.display().to_string())
                                .unwrap_or_default()
                        })
                    })
                    .truncate(),
                ),
            )
            .child(
                secondary_button(tr("transfer.select_path"), || pick(false))
                    .disabled(|| draft().with(|d| d.busy)),
            ),
    );
    if mode.export() {
        body = body.child(option(
            tr("transfer.zip"),
            || draft().with(|d| d.zip),
            |v| {
                change(|d| d.zip = v);
                review();
            },
        ));
    }
    if mode == Mode::Module {
        body = body.child(title("scaffold.module_name")).child(
            text_field()
                .w_full()
                .h(px(30.))
                .test_id("transfer-module-name")
                .disabled(busy)
                .placeholder(tr_string("transfer.rename"))
                .value(|| draft().with(|d| d.rename.clone()))
                .on_change(|s: &str| change(|d| d.rename = s.into()))
                .on_submit(|_: &str| review()),
        );
    }
    if matches!(mode, Mode::Module | Mode::Scope) {
        body = body.child(when(
            || draft().with(|d| d.review.is_none()),
            || text(tr("transfer.confirmation")),
        ));
    }
    if mode == Mode::Scope {
        body.child(scope::details())
    } else {
        body.child(file_list())
    }
}

fn content(mode: Mode) -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    let disabled = || draft().with(|d| !d.ready() && d.complete.is_none());
    let confirm = move || {
        matches!(mode, Mode::Module | Mode::Scope)
            && draft().with(|d| d.review.is_none() && d.complete.is_none())
    };
    let done = computed(|| draft().with(|d| d.complete.is_some()));
    dialog_surface(Lucide::FolderOpen, mode.key())
        .child(
            view()
                .flex_col()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .gap_3()
                .px(px(if mode == Mode::Pcid { 38. } else { 24. }))
                .py_4()
                .child(dynamic(move || {
                    if done.get() {
                        view()
                            .flex_col()
                            .w_full()
                            .gap_2()
                            .child(title(if mode == Mode::Migrate {
                                "transfer.migrated"
                            } else {
                                "transfer.imported"
                            }))
                            .child(text(|| {
                                draft().with(|d| {
                                    d.complete
                                        .as_ref()
                                        .and_then(|r| r.backup.as_ref())
                                        .map(|p| p.display().to_string())
                                        .unwrap_or_default()
                                })
                            }))
                            .child(when(
                                || {
                                    draft().with(|d| {
                                        d.complete.as_ref().is_some_and(|r| r.install_dependencies)
                                    })
                                },
                                || text(tr("transfer.install")).test_id("transfer-install"),
                            ))
                            .into_element()
                    } else if mode == Mode::Pcid {
                        pcid::content().into_element()
                    } else {
                        source(mode).into_element()
                    }
                }))
                .child(when(
                    || draft().with(|d| !d.error.is_empty()),
                    || {
                        text(|| draft().with(|d| d.error.clone()))
                            .text_size(px(12.))
                            .text_color(|| theme().destructive)
                    },
                )),
        )
        .child(
            dialog_footer()
                .child(when(
                    move || !done.get() && disabled(),
                    move || {
                        text(move || {
                            draft().with(|d| {
                                if matches!(mode, Mode::Pcid | Mode::ExportModule)
                                    && d.modules.is_empty()
                                {
                                    tr(if d.context.as_ref().is_none_or(|p| p.modules.is_empty()) {
                                        "transfer.no_modules"
                                    } else {
                                        "transfer.hint_select_modules"
                                    })()
                                } else if d.paths.is_empty() && mode != Mode::Migrate {
                                    tr("transfer.hint_select_path")()
                                } else if mode == Mode::Scope
                                    && let Some(plan) = &d.review
                                    && !plan.conflicts.is_empty()
                                {
                                    let remaining =
                                        d.choices.iter().filter(|c| c.is_none()).count();
                                    if remaining > 0 {
                                        SharedString::from(
                                            nsh_core::t!("transfer.hint_resolve_conflicts")
                                                .replace("{count}", &remaining.to_string()),
                                        )
                                    } else {
                                        SharedString::default()
                                    }
                                } else {
                                    SharedString::default()
                                }
                            })
                        })
                        .test_id("transfer-disabled-reason")
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                    },
                ))
                .child(when(
                    move || {
                        done.get()
                            && draft().with(|d| {
                                d.context
                                    .as_ref()
                                    .is_some_and(|p| p.root == store::current_project_root())
                            })
                    },
                    || {
                        secondary_button(tr("transfer.sync"), || {
                            close();
                            store::trigger_sync()
                        })
                    },
                ))
                .child(when(
                    move || !done.get(),
                    move || {
                        secondary_button(
                            move || {
                                tr(if confirm() {
                                    "transfer.no"
                                } else {
                                    "modals.cancel"
                                })()
                            },
                            close,
                        )
                        .min_w(px(76.))
                        .disabled(|| draft().with(|d| d.applying))
                    },
                ))
                .child(
                    primary_button(
                        move || {
                            tr(if confirm() {
                                "transfer.yes"
                            } else {
                                "modals.ok"
                            })()
                        },
                        advance,
                    )
                    .min_w(px(76.))
                    .disabled(disabled)
                    .style_when(disabled, |s| s.opacity(0.48)),
                ),
        )
}
