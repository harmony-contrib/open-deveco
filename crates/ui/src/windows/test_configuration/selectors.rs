use super::*;
use crate::controls::{popup_menu, popup_selection, select_trigger};

fn browse(field: Scope) {
    let child = if Scope::Suite.visible(field) && profile().file.is_empty() {
        Child::MissingFile
    } else {
        Child::Choices(field)
    };
    editor().update(|d| d.child = Some(child));
}

fn field_row(field: Scope) -> View {
    let pick = if matches!(field, Scope::File | Scope::Package) {
        Lucide::Folder
    } else {
        Lucide::ListTree
    };
    let anchor = element_ref();
    crate::controls::viewport::reveal_field(anchor);
    let focused = signal(false);
    anchor.on_focus_in(move || focused.set(true));
    anchor.on_focus_out(move || focused.set(false));
    effect(move || {
        if focused.get() {
            crate::controls::popup_key("shift+enter", move || browse(field));
        }
    });
    form_row(
        field.label(),
        view()
            .w_full()
            .min_w(px(0.))
            .flex_row()
            .items_center()
            .gap_1()
            .child(
                text_field()
                    .element_ref(&anchor)
                    .test_id(&format!("value-{}", field.label()))
                    .flex_1()
                    .min_w(px(0.))
                    .h(px(27.))
                    .value(move || profile().field(field).to_owned())
                    .on_change(move |v: &str| update(|p| p.set(field, v))),
            )
            .child(
                icon_button(pick, tr(field.label()), || false, move || browse(field))
                    .test_id(&format!("browse-{}", field.label())),
            ),
    )
}

pub(super) fn fields() -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_2p5()
        .child(form_row(
            "run_config.module",
            popup_menu()
                .trigger(
                    select_trigger()
                        .test_id("test-module")
                        .label(tr("run_config.module"))
                        .w(px(300.))
                        .max_w(relative(1.))
                        .h(px(27.))
                        .child(lucide_icon(Lucide::Folder, 14., || color(theme().ring)))
                        .child(
                            text(|| profile().module)
                                .flex_1()
                                .truncate()
                                .min_w(px(0.))
                                .text_size(px(13.)),
                        )
                        .child(lucide_icon(Lucide::ChevronDown, 13., || {
                            color(theme().muted_foreground)
                        })),
                )
                .child(dynamic(|| {
                    modules()
                        .into_iter()
                        .map(|name| {
                            menu_action(name.clone(), move || update(|p| p.select_module(&name)))
                                .into_element()
                        })
                        .collect::<Vec<_>>()
                })),
        ))
        .child(form_row(
            "test_configuration.test",
            nsh_base::radio_group()
                .accessibility_label(tr("test_configuration.test"))
                .flex_row()
                .w_full()
                .flex_wrap()
                .gap_2()
                .children(Scope::ALL.map(|scope| {
                    let checked = move || profile().scope == scope;
                    nsh_base::radio()
                        .test_id(scope.key())
                        .checked(checked)
                        .accessibility_label(tr(scope.key()))
                        .on_change(move |_: &bool| update(|p| p.scope = scope))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                        .child(
                            view()
                                .size(px(14.))
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .border_1()
                                .border_color(move || {
                                    if checked() {
                                        theme().ring
                                    } else {
                                        theme().border
                                    }
                                })
                                .child(when(checked, || {
                                    view().size(px(8.)).rounded_full().bg(|| theme().ring)
                                })),
                        )
                        .child(text(tr(scope.key())).text_size(px(13.)))
                        .into_element()
                })),
        ))
        .children(Scope::ALL.map(|field| {
            when(
                move || field.visible(profile().scope),
                move || field_row(field),
            )
            .into_element()
        }))
}

fn choice_dialog() -> View {
    crate::modals::dismiss_on_escape(close_child);
    let query = signal(String::new());
    let values = computed(move || {
        let Some(Child::Choices(field)) = editor().with(|d| d.child) else {
            return vec![];
        };
        let p = profile();
        let mut values = tree().with(|t| p.choices(field, &t.suites));
        let filter = query.get().to_lowercase();
        if !filter.is_empty() {
            values.retain(|v| v.to_lowercase().contains(&filter));
        }
        values
    });
    let selected = popup_selection(move || values.get().len());
    let accept = move || {
        if let Some(Child::Choices(field)) = editor().with_untracked(|d| d.child)
            && let Some(v) = values.get().get(selected.get())
        {
            update(|p| p.set(field, v));
            close_child();
        }
    };
    view()
        .size_full()
        .flex_col()
        .min_h(px(0.))
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(title("test_configuration.choose"))
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .px_3()
                .gap_2()
                .flex_col()
                .child(
                    text_field()
                        .test_id("test-picker-search")
                        .auto_focus(true)
                        .w_full()
                        .placeholder(tr_string("testing.search"))
                        .on_change(move |v: &str| {
                            query.set(v.into());
                            selected.set(0);
                        })
                        .on_submit(move |_: &str| accept()),
                )
                .child(
                    scroll()
                        .w_full()
                        .flex_1()
                        .min_h(px(0.))
                        .bg(|| theme().background)
                        .child(
                            view()
                                .w_full()
                                .flex_col()
                                .p_1()
                                .child(when(
                                    move || values.get().is_empty(),
                                    || {
                                        text(tr("testing.no_match"))
                                            .p_2()
                                            .text_size(px(13.))
                                            .text_color(|| theme().muted_foreground)
                                    },
                                ))
                                .child(each(
                                    move || values.get(),
                                    |v| v.clone(),
                                    move |item, index| {
                                        let active = move || selected.get() == index.get();
                                        let anchor = element_ref();
                                        effect(move || {
                                            if active() {
                                                nsh_core::element::after_render(move || {
                                                    anchor.reveal(Default::default())
                                                });
                                            }
                                        });
                                        button()
                                            .w_full()
                                            .h(px(25.))
                                            .element_ref(&anchor)
                                            .px_2()
                                            .justify_start()
                                            .selected(active)
                                            .style_when(active, |s| {
                                                s.bg(|| theme().ring.opacity(0.18))
                                            })
                                            .hover(|s| s.bg(|| theme().accent))
                                            .on_press(move || {
                                                selected.set(index.get());
                                                accept();
                                            })
                                            .child(
                                                text(move || item.get())
                                                    .flex_1()
                                                    .truncate()
                                                    .text_size(px(13.)),
                                            )
                                    },
                                )),
                        ),
                ),
        )
        .child(
            buttons()
                .child(secondary_button(tr("modals.cancel"), close_child))
                .child(
                    primary_button(tr("modals.ok"), accept)
                        .disabled(move || values.get().is_empty()),
                ),
        )
}
pub(super) fn window() -> View {
    view()
        .child(tool_window(
            "test-configuration-choices",
            WindowKind::Dialog,
            (480., 380.),
            tr_string("test_configuration.choose"),
            || editor().with(|d| matches!(d.child, Some(Child::Choices(_)))),
            |opened| {
                if !opened {
                    close_child()
                }
            },
            choice_dialog,
        ))
        .child(tool_window(
            "test-configuration-missing-file",
            WindowKind::Dialog,
            (350., 144.),
            tr_string("test_configuration.browse_error"),
            || editor().with(|d| d.child == Some(Child::MissingFile)),
            |opened| {
                if !opened {
                    close_child()
                }
            },
            || {
                crate::modals::dismiss_on_escape(close_child);
                view()
                    .size_full()
                    .bg(|| theme().sidebar)
                    .text_color(|| theme().foreground)
                    .flex_col()
                    .child(title("test_configuration.browse_error"))
                    .child(
                        text(tr("test_configuration.choose_file"))
                            .flex_1()
                            .px_4()
                            .py_2()
                            .text_size(px(13.)),
                    )
                    .child(buttons().child(primary_button(tr("modals.ok"), close_child)))
            },
        ))
}
