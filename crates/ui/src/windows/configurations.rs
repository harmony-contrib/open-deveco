//! Project-owned Run/Debug Configurations dialog.
mod hvigor_picker;
mod pages;
mod target_picker;
mod tool_picker;

use nsh_base::theme;
use nsh_core::{desktop::WindowKind, prelude::*};
use open_deveco_core::{BuildTarget, Deployment};

use crate::controls::{
    button, icon_button, icon_menu_action, icon_menu_radio_action, lucide_icon, menu_action,
    option_checkbox, popup_menu, primary_button, secondary_button, secondary_icon_button,
    select_trigger, state_checkbox, text_field,
};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store::{
    self,
    configurations::{self as profiles, Field, ValidationField},
};

pub(crate) fn delete_dialog() -> impl IntoElement {
    when(profiles::delete_confirm_open, || {
        crate::modals::dismiss_on_escape(profiles::cancel_delete);
        let name = profiles::delete_confirm_name();
        let prompt = nsh_core::t!("run_config.confirm_delete", name = name);
        crate::controls::modal_backdrop(
            tr("run_config.remove"),
            crate::controls::modal_shell(420.)
                .test_id("run-config-delete-dialog")
                .text_color(|| theme().foreground)
                .child(crate::controls::tool_title(
                    Lucide::Trash,
                    tr("run_config.remove"),
                ))
                .child(text(prompt).w_full().text_size(px(13.)))
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(
                            secondary_button(tr("modals.cancel"), profiles::cancel_delete)
                                .test_id("run-config.cancel-delete"),
                        )
                        .child(
                            crate::controls::destructive_button(
                                tr("modals.delete"),
                                profiles::confirm_delete,
                            )
                            .test_id("run-config.confirm-delete"),
                        ),
                ),
        )
    })
}

pub(crate) fn window() -> impl IntoElement {
    super::tool_window(
        "run-configurations",
        WindowKind::Dialog,
        (937., 678.),
        tr_string("run_config.title"),
        profiles::is_open,
        |open| {
            if !open {
                profiles::close()
            }
        },
        content,
    )
}

fn content() -> impl IntoElement {
    crate::modals::dismiss_on_escape(move || {
        if profiles::external_tool_picker().is_some() {
            profiles::cancel_external_tool_picker();
        } else if profiles::configuration_picker().is_some() {
            profiles::cancel_configuration_picker();
        } else if profiles::hvigor_task_picker().is_some() {
            profiles::cancel_hvigor_task_picker();
        } else {
            profiles::close();
        }
    });
    let blocked = move || {
        profiles::external_tool_picker().is_some()
            || profiles::configuration_picker().is_some()
            || profiles::hvigor_task_picker().is_some()
    };
    view()
        .relative()
        .w_full()
        .h_full()
        .child(
            super::modal_background(blocked)
                .w_full()
                .h_full()
                .flex_col()
                .min_h(px(0.))
                .bg(|| theme().sidebar)
                .text_color(|| theme().foreground)
                .child(
                    crate::controls::viewport::title_bar(34.).child(
                        crate::controls::viewport::centered_title().child(
                            text(tr("run_config.title"))
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(13.)),
                        ),
                    ),
                )
                .child(view().w_full().h(px(1.)).bg(|| theme().border))
                .child(
                    view()
                        .flex_row()
                        .flex_1()
                        .min_h(px(0.))
                        .w_full()
                        .child(sidebar())
                        .child(details()),
                )
                .child(when(
                    || profiles::error().is_some(),
                    || {
                        view()
                            .test_id("run-config-error")
                            .w_full()
                            .px_4()
                            .py_1p5()
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .border_t_1()
                            .border_color(|| theme().border)
                            .bg(|| theme().destructive.opacity(0.08))
                            .child(lucide_icon(Lucide::CircleX, 13., || {
                                color(theme().destructive)
                            }))
                            .child(
                                text(|| profiles::error().unwrap_or_default())
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(12.))
                                    .text_color(|| theme().destructive),
                            )
                    },
                ))
                .child(footer()),
        )
        .child(when(
            move || profiles::external_tool_picker().is_some(),
            tool_picker::modal,
        ))
        .child(when(
            move || profiles::configuration_picker().is_some(),
            target_picker::modal,
        ))
        .child(when(
            move || profiles::hvigor_task_picker().is_some(),
            hvigor_picker::modal,
        ))
}

fn attach_validation_focus(anchor: ElementRef, field: ValidationField) {
    effect(move || {
        if let Some(issue) = profiles::active_issue()
            && issue.field == field
            && issue.focus_pending
        {
            let nonce = issue.nonce;
            nsh_core::element::after_render(move || {
                if profiles::take_focus(nonce) {
                    anchor.reveal(
                        nsh_core::RevealOptions::default()
                            .vertical(nsh_core::ScrollAlignment::Nearest),
                    );
                    anchor.focus();
                }
            });
        }
    });
}

fn form_text_field() -> nsh_core::element::Input {
    text_field().hover(|s| s.border_color(|| theme().ring.opacity(0.65)))
}

fn validated_text_field(field: ValidationField) -> nsh_core::element::Input {
    let anchor = element_ref();
    attach_validation_focus(anchor, field);
    let invalid = move || profiles::is_field_invalid(field);
    crate::controls::text_field_with_ref(anchor)
        .style_when(invalid, |s| s.border_color(|| theme().destructive))
        .hover(move |s| {
            s.border_color(move || {
                if invalid() {
                    theme().destructive
                } else {
                    theme().ring.opacity(0.65)
                }
            })
        })
        .focus(move |s| {
            s.border_color(move || {
                if invalid() {
                    theme().destructive
                } else {
                    theme().ring
                }
            })
        })
}

fn details() -> impl IntoElement {
    let selected = profiles::active_tab;
    let tabs = [
        "run_config.general",
        "run_config.debugger",
        "run_config.multi",
        "run_config.diagnostics",
    ];
    view()
        .flex_col()
        .h_full()
        .min_w(px(0.))
        .flex_1()
        .child(
            view()
                .w_full()
                .px_4()
                .pt_3()
                .pb_1()
                .flex_row()
                .items_center()
                .gap_2()
                .flex_wrap()
                .flex_shrink_0()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .flex_1()
                        .min_w(px(156.))
                        .child(text(tr("run_config.name")).text_size(px(13.)))
                        .child(
                            validated_text_field(ValidationField::Name)
                                .test_id("configuration-name")
                                .flex_1()
                                .min_w(px(60.))
                                .max_w(px(232.))
                                .h(px(28.))
                                .value(|| profiles::draft().config.name)
                                .on_change(|v: &str| {
                                    profiles::update(|d| d.config.name = v.into())
                                }),
                        ),
                )
                .child(when(
                    || {
                        let config = profiles::draft().config;
                        profiles::kind_relevance(config.kind).allow_multiple
                            && config.deployment != Deployment::InstallOnly
                    },
                    || {
                        option_checkbox(
                            "run_config.multiple",
                            || profiles::draft().config.allow_multiple,
                            |v| profiles::update(|d| d.config.allow_multiple = v),
                        )
                    },
                ))
                .child(option_checkbox(
                    "run_config.share",
                    || profiles::draft().config.store_as_file,
                    |v| profiles::update(|d| d.config.store_as_file = v),
                )),
        )
        .child(
            view()
                .w_full()
                .flex_shrink_0()
                .px_3()
                .flex_row()
                .flex_wrap()
                .items_center()
                .border_b_1()
                .border_color(|| theme().border)
                .child(dynamic(move || {
                    let kind = profiles::draft().config.kind;
                    view()
                        .w_full()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .children(
                            tabs.into_iter()
                                .enumerate()
                                .filter(move |(index, _)| profiles::tab_available(kind, *index))
                                .map(move |(index, key)| {
                                    let current = move || selected() == index;
                                    button()
                                        .test_id(key)
                                        .flex_shrink_0()
                                        .max_w(relative(1.))
                                        .selected(current)
                                        .on_press(move || profiles::select_tab(index))
                                        .cursor_pointer()
                                        .h(px(36.))
                                        .px_2p5()
                                        .items_center()
                                        .justify_center()
                                        .border_b(px(2.))
                                        .border_color(move || {
                                            if current() {
                                                theme().ring
                                            } else {
                                                AdaptiveColor::TRANSPARENT
                                            }
                                        })
                                        .hover(|s| s.bg(|| theme().foreground.opacity(0.05)))
                                        .child(
                                            text(tr(key))
                                                .text_size(px(13.))
                                                .text_color(|| theme().foreground),
                                        )
                                        .into_element()
                                }),
                        )
                })),
        )
        .child(when(move || selected() == 0, || page(pages::general())))
        .child(when(move || selected() == 1, || page(pages::debugger())))
        .child(when(move || selected() == 2, || page(pages::multi())))
        .child(when(move || selected() == 3, || page(pages::diagnostics())))
}

fn page(body: impl IntoElement) -> impl IntoElement {
    scroll()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .child(view().w_full().px_4().py_3().child(body))
}

fn form() -> View {
    view().w_full().flex_col().gap_2p5()
}

fn sidebar() -> impl IntoElement {
    let expanded = signal(true);
    let hot = signal(false);
    let rows = computed(profiles::grouped_rows);
    let runnable_candidates = signal(Vec::<(String, String, String, std::path::PathBuf)>::new());
    let runnable_seq = signal(0u64);
    effect(move || {
        if !profiles::is_open() {
            return;
        }
        let next = runnable_seq.get_untracked().wrapping_add(1);
        runnable_seq.set(next);
        let Some((path, language, text)) = profiles::active_file_runnable_input() else {
            runnable_candidates.set(Vec::new());
            return;
        };
        spawn(async move {
            if let Ok(found) =
                blocking(move || profiles::resolve_runnable_candidates(path, language, text)).await
                && runnable_seq.get_untracked() == next
            {
                runnable_candidates.set(found);
            }
        });
    });
    view()
        .w(relative(0.285))
        .min_w(px(136.))
        .max_w(px(267.))
        .h_full()
        .flex_col()
        .flex_shrink_0()
        .border_r_1()
        .border_color(|| theme().border)
        .child(
            view()
                .w_full()
                .flex_row()
                .gap_0p5()
                .items_center()
                .px_1()
                .h(px(29.))
                .border_b_1()
                .border_color(|| theme().border)
                .child(
                    popup_menu()
                        .trigger(
                            view()
                                .test_id("run-config-add")
                                .accessible(true)
                                .label(tr("run_config.new"))
                                .focusable(true)
                                .cursor_pointer()
                                .w(px(24.))
                                .h(px(24.))
                                .items_center()
                                .justify_center()
                                .rounded(px(4.))
                                .hover(|s| s.bg(|| theme().accent))
                                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                                .tooltip(crate::controls::hint_tooltip(tr("run_config.new")))
                                .child(lucide_icon(Lucide::Plus, 14., || {
                                    color(theme().foreground)
                                })),
                        )
                        .children(open_deveco_core::RunConfigurationKind::ALL.into_iter().map(
                            |kind| {
                                menu_action(tr(kind.label_key()), move || profiles::add_kind(kind))
                                    .test_id(&format!("run-config-add-{kind:?}"))
                            },
                        ))
                        .children(profiles::plugin_run_types().into_iter().map(|spec| {
                            let spec_id = spec.id.clone();
                            menu_action(spec.title, move || profiles::add_plugin_kind(&spec_id))
                                .test_id(&format!("run-config-add-plugin.{}", spec.id))
                        }))
                        .child(dynamic(move || {
                            runnable_candidates
                                .get()
                                .into_iter()
                                .map(|(label, kind, name, path)| {
                                    menu_action(label, move || {
                                        if profiles::match_and_add_runnable(
                                            &kind,
                                            &name,
                                            Some(&path),
                                        )
                                        .is_some()
                                        {
                                            profiles::open();
                                        }
                                    })
                                    .into_element()
                                })
                                .collect::<Vec<_>>()
                        })),
                )
                .child(
                    icon_button(
                        Lucide::Minus,
                        tr("run_config.remove"),
                        || false,
                        profiles::remove,
                    )
                    .test_id("run-config.remove")
                    .disabled(move || rows.get().1.len() < 2)
                    .style_when(move || rows.get().1.len() < 2, |s| s.opacity(0.4)),
                )
                .child(icon_button(
                    Lucide::Copy,
                    tr("run_config.copy"),
                    || false,
                    || profiles::add(true),
                ))
                .child(icon_button(
                    Lucide::ListOrdered,
                    tr("run_config.sort"),
                    || false,
                    profiles::sort_rows,
                )),
        )
        .child(
            button()
                .on_press(move || expanded.set(!expanded.get()))
                .cursor_pointer()
                .w_full()
                .flex_row()
                .items_center()
                .justify_start()
                .gap_1()
                .px_2()
                .h(px(26.))
                .rounded(px(4.))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .child(
                    when(
                        move || expanded.get(),
                        || lucide_icon(Lucide::ChevronDown, 13., || color(theme().foreground)),
                    )
                    .otherwise(|| {
                        lucide_icon(Lucide::ChevronRight, 13., || color(theme().foreground))
                    }),
                )
                .child(lucide_icon(Lucide::Blocks, 15., || color(theme().ring)))
                .child(
                    text(tr("run_config.group"))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
        )
        .child(
            scroll().flex_1().min_h(px(0.)).w_full().child(
                view()
                    .w_full()
                    .px_1()
                    .flex_col()
                    .child(each(
                        move || {
                            if expanded.get() { rows.get().1 } else { vec![] }
                        },
                        |row| row.index,
                        move |item, _| {
                            let row = item.get_untracked();
                            let i = row.index;
                            let kind = row.kind;
                            let selected = move || rows.get().0 == i;
                            let anchor = element_ref();
                            effect(move || {
                                if selected() {
                                    nsh_core::element::after_render(move || {
                                        anchor.reveal(
                                            nsh_core::RevealOptions::default()
                                                .vertical(nsh_core::ScrollAlignment::Nearest),
                                        );
                                    });
                                }
                            });
                            button()
                                .element_ref(&anchor)
                                .selected(selected)
                                .on_press(move || profiles::select(i))
                                .cursor_pointer()
                                .w_full()
                                .h(px(24.))
                                .flex_row()
                                .items_center()
                                .justify_start()
                                .gap_2()
                                .pl(px(36.))
                                .pr_2()
                                .rounded(px(4.))
                                .bg(move || {
                                    if selected() {
                                        theme().ring.opacity(0.19)
                                    } else {
                                        AdaptiveColor::TRANSPARENT
                                    }
                                })
                                .hover(move |s| {
                                    s.bg(move || {
                                        theme().ring.opacity(if selected() { 0.22 } else { 0.08 })
                                    })
                                })
                                .child(lucide_icon(
                                    match kind {
                                        open_deveco_core::RunConfigurationKind::App => {
                                            Lucide::Blocks
                                        }
                                        open_deveco_core::RunConfigurationKind::OhosTest
                                        | open_deveco_core::RunConfigurationKind::LocalTest => {
                                            Lucide::FlaskConical
                                        }
                                        open_deveco_core::RunConfigurationKind::Native => {
                                            Lucide::Cpu
                                        }
                                        open_deveco_core::RunConfigurationKind::Compound => {
                                            Lucide::Layers
                                        }
                                        open_deveco_core::RunConfigurationKind::Attach => {
                                            Lucide::Link
                                        }
                                        open_deveco_core::RunConfigurationKind::HvigorTask => {
                                            Lucide::Hammer
                                        }
                                        open_deveco_core::RunConfigurationKind::Plugin => {
                                            Lucide::Puzzle
                                        }
                                    },
                                    15.,
                                    move || color(theme().ring),
                                ))
                                .child(
                                    text(move || item.get().name)
                                        .flex_1()
                                        .min_w(px(0.))
                                        .truncate()
                                        .text_size(px(13.))
                                        .text_color(move || theme().foreground),
                                )
                                .child(when(
                                    move || item.get().pinned,
                                    move || {
                                        view()
                                            .test_id(&format!("run-config-row-pinned.{i}"))
                                            .accessible(true)
                                            .label(tr("run_config.pinned"))
                                            .flex_shrink_0()
                                            .tooltip(crate::controls::hint_tooltip(tr(
                                                "run_config.pinned",
                                            )))
                                            .child(lucide_icon(Lucide::Pin, 11., || {
                                                color(theme().ring)
                                            }))
                                    },
                                ))
                                .child(when(
                                    move || {
                                        item.get().kind
                                            != open_deveco_core::RunConfigurationKind::App
                                    },
                                    move || {
                                        text(tr(item.get().kind.label_key()))
                                            .text_size(px(10.5))
                                            .text_color(|| theme().muted_foreground)
                                    },
                                ))
                        },
                    ))
                    .child(
                        button()
                            .on_press(move || hot.set(!hot.get()))
                            .cursor_pointer()
                            .w_full()
                            .h(px(26.))
                            .px_1()
                            .flex_row()
                            .items_center()
                            .justify_start()
                            .gap_1()
                            .rounded(px(4.))
                            .hover(|s| s.bg(|| theme().accent))
                            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                            .child(lucide_icon(
                                move || {
                                    if hot.get() {
                                        Lucide::ChevronDown
                                    } else {
                                        Lucide::ChevronRight
                                    }
                                },
                                13.,
                                || color(theme().foreground),
                            ))
                            .child(lucide_icon(Lucide::RefreshCw, 15., || color(theme().ring)))
                            .child(
                                text(tr("run_config.hot_reload"))
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD),
                            ),
                    )
                    .child(when(
                        move || hot.get(),
                        || {
                            let unavailable = || {
                                let c = profiles::draft().config;
                                store::build_busy()
                                    || !matches!(c.target, BuildTarget::Hap | BuildTarget::Hsp)
                                    || c.build_mode != open_deveco_core::BuildMode::Debug
                            };
                            button()
                                .h(px(26.))
                                .w_full()
                                .pl(px(36.))
                                .pr_2()
                                .flex_row()
                                .items_center()
                                .justify_start()
                                .gap_1()
                                .rounded(px(4.))
                                .hover(|s| s.bg(|| theme().accent))
                                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                                .disabled(unavailable)
                                .style_when(unavailable, |s| s.opacity(0.5))
                                .cursor_pointer()
                                .tooltip(crate::controls::hint_tooltip(tr("run_config.hot_tip")))
                                .on_press(|| {
                                    if profiles::apply(true) {
                                        store::hot_reload()
                                    }
                                })
                                .child(lucide_icon(Lucide::Play, 14., || color(theme().ring)))
                                .child(
                                    text(tr("run_config.hot_start"))
                                        .flex_1()
                                        .min_w(px(0.))
                                        .truncate()
                                        .text_size(px(13.)),
                                )
                        },
                    )),
            ),
        )
}

fn section(key: &'static str) -> View {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .pt_1()
        .child(
            text(tr(key))
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(13.)),
        )
        .child(view().flex_1().h(px(1.)).bg(|| theme().border))
}

fn row(key: &'static str, content: impl IntoElement) -> View {
    crate::modals::dialogs::form_row(key, content)
}

fn indented(content: impl IntoElement) -> View {
    view().pl(px(22.)).w_full().items_start().child(content)
}

fn trigger(key: &'static str, label: impl Fn() -> String + 'static) -> View {
    let anchor = element_ref();
    crate::controls::viewport::reveal_field(anchor);
    if key == "run_config.product" {
        attach_validation_focus(anchor, ValidationField::Variant);
    }
    let invalid = move || {
        matches!(key, "run_config.product" | "run_config.target")
            && profiles::is_field_invalid(ValidationField::Variant)
    };
    select_trigger()
        .element_ref(&anchor)
        .w(px(248.))
        .max_w(relative(1.))
        .h(px(28.))
        .label(tr(key))
        .test_id(key)
        .style_when(invalid, |s| s.border_color(|| theme().destructive))
        .hover(move |s| {
            s.bg(|| theme().accent).border_color(move || {
                if invalid() {
                    theme().destructive
                } else {
                    theme().ring.opacity(0.65)
                }
            })
        })
        .child(
            text(label)
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        )
        .child(lucide_icon(Lucide::ChevronDown, 14., || {
            color(theme().muted_foreground)
        }))
}

fn picker(key: &'static str, field: Field) -> View {
    let options = computed(move || profiles::options(field));
    let current = move || {
        let c = profiles::draft().config;
        match field {
            Field::Module => c.module_name,
            Field::Product => c.product_name,
            Field::Target => c.target_name,
            Field::Mode => c.build_mode.as_str().into(),
            Field::Ability => c.ability_name,
        }
    };
    row(
        key,
        popup_menu()
            .trigger(trigger(key, current))
            .child(dynamic(move || {
                options
                    .get()
                    .into_iter()
                    .map(|v| {
                        let value = v.clone();
                        let active = v.clone();
                        icon_menu_radio_action(
                            move || current() == active,
                            v,
                            move || profiles::set(field, &value),
                        )
                        .into_element()
                    })
                    .collect::<Vec<_>>()
            })),
    )
}

fn artifact_picker() -> impl IntoElement {
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1p5()
        .children(store::arkui_x::targets().into_iter().map(|target| {
            crate::controls::scope_chip(
                store::arkui_x::label(target),
                move || profiles::draft().config.target == target,
                move || profiles::update(|d| d.config.target = target),
            )
            .into_element()
        }))
}

fn footer() -> impl IntoElement {
    view()
        .w_full()
        .flex_shrink_0()
        .border_t_1()
        .border_color(|| theme().border)
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap_2()
        .px_4()
        .py_3()
        .child(when(
            || profiles::draft().config.target == BuildTarget::Hap,
            || {
                view()
                    .flex_row()
                    .items_center()
                    .child(
                        secondary_icon_button(Lucide::Play, tr("toolbar.run"), || {
                            profiles::launch_from_editor(profiles::LaunchIntent::Run);
                        })
                        .disabled(store::run_output::conflicting_busy),
                    )
                    .child(
                        popup_menu()
                            .trigger(
                                view()
                                    .accessible(true)
                                    .focusable(true)
                                    .h(px(28.))
                                    .w(px(26.))
                                    .items_center()
                                    .justify_center()
                                    .rounded(move || theme().radius)
                                    .bg(|| theme().secondary)
                                    .border_1()
                                    .border_color(|| theme().border)
                                    .hover(|s| s.bg(|| theme().accent))
                                    .focus_visible(|s| {
                                        s.outline(px(2.)).outline_color(|| theme().ring)
                                    })
                                    .tooltip(crate::controls::hint_tooltip(tr("toolbar.debug")))
                                    .cursor_pointer()
                                    .child(lucide_icon(Lucide::ChevronDown, 14., || {
                                        color(theme().foreground)
                                    })),
                            )
                            .child(
                                icon_menu_action(
                                    Some(Lucide::Bug),
                                    tr("toolbar.debug"),
                                    None,
                                    || {
                                        profiles::launch_from_editor(profiles::LaunchIntent::Debug);
                                    },
                                )
                                .disabled(|| {
                                    store::run_output::conflicting_busy() || store::debug_active()
                                }),
                            ),
                    )
            },
        ))
        .child(secondary_button(tr("modals.cancel"), profiles::close).test_id("cancel-profile"))
        .child(
            secondary_button(tr("settings.apply"), || {
                profiles::apply(false);
            })
            .test_id("apply-profile")
            .disabled(|| !profiles::changed())
            .style_when(|| !profiles::changed(), |s| s.opacity(0.5)),
        )
        .child(
            primary_button(tr("modals.ok"), || {
                profiles::confirm();
            })
            .test_id("ok-profile")
            .min_w(px(72.)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::LanguageOption;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use std::time::Duration;

    #[component]
    fn ConfigurationHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        view()
            .flex_col()
            .child(primary_button("Open", profiles::open))
            .child(window())
    }

    #[component]
    fn NarrowEditor() -> impl IntoElement {
        untracked(|| {
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            profiles::open();
            profiles::update(|draft| {
                draft.config.symbol_directories =
                    vec!["/very-long-path".repeat(36), "/short".into()];
                draft.config.multi_deploy = true;
            });
        });
        content()
    }

    fn visible_in_width(app: &Headless, selector: &str, right: Points) -> Result<(), String> {
        let bounds = app
            .screen()
            .layout(selector)?
            .ok_or_else(|| format!("missing {selector}"))?
            .bounds;
        assert!(
            bounds.size.width > px(0.)
                && bounds.origin.x >= px(0.)
                && bounds.origin.x + bounds.size.width <= right,
            "{selector}: {bounds:?}"
        );
        Ok(())
    }

    #[test]
    fn narrow_configuration_keeps_name_tabs_form_and_symbol_actions_visible() -> Result<(), String>
    {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<NarrowEditor>());
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(460.), px(760.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:configuration-name")?;
        for selector in [
            "id:configuration-name",
            "id:run_config.general",
            "id:run_config.debugger",
            "id:run_config.multi",
            "id:run_config.diagnostics",
            "id:run_config.module",
            "id:run_config.product",
            "id:run_config.target",
            "id:apply-profile",
        ] {
            visible_in_width(&app, selector, px(460.))?;
        }
        app.press("id:run_config.debugger")?;
        app.wait_for("id:run_config.symbol.0")?;
        for selector in [
            "id:run_config.debug_type",
            "id:run_config.symbol.0",
            "id:run_config.remove_dir",
            "id:run_config.up",
            "id:run_config.down",
            "id:run_config.port",
        ] {
            visible_in_width(&app, selector, px(460.))?;
        }
        assert!(!app.screen().enabled("id:run_config.up")?);
        app.press("id:run_config.symbol.1")?;
        assert!(app.screen().enabled("id:run_config.up")?);
        assert!(!app.screen().enabled("id:run_config.down")?);
        app.press("id:run_config.up")?;
        assert!(app.screen().selected("id:run_config.symbol.0")?);
        app.press("id:run_config.remove_dir")?;
        assert!(!app.screen().matches("id:run_config.symbol.1")?);
        let port = "id:run_config.port";
        app.clear(port)?;
        assert_eq!(app.screen().input_text(port)?, Some(""));
        app.press("id:apply-profile")?;
        app.wait_for("Enter a port number between 1 and 65535.")?;
        app.type_text(port, "45678")?;
        assert_eq!(app.screen().input_text(port)?, Some("45678"));
        app.press("id:run_config.multi")?;
        app.wait_for("All Modules")?;
        let all = app.screen().accessibility(Some("All Modules"))?.unwrap();
        assert_eq!(all.checked, Some(nsh_core::Checked::False));
        assert!(all.disabled);
        app.press("id:run_config.debugger")?;
        app.wait_for(port)?;
        assert_eq!(app.screen().input_text(port)?, Some("45678"));
        Ok(())
    }

    #[component]
    fn ConfigurationMenus() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        let keys = [
            "run_config.module",
            "run_config.product",
            "run_config.target",
            "run_config.mode",
            "run_config.ability",
            "run_config.deploy",
            "run_config.debug_type",
        ];
        view()
            .w_full()
            .flex_col()
            .child(text_field().test_id("menu.start").w(px(200.)))
            .children(keys.map(|key| {
                popup_menu()
                    .trigger(trigger(key, move || key.into()))
                    .child(menu_action(format!("Choose {key}"), || {}))
                    .into_element()
            }))
    }

    #[test]
    fn tab_and_return_reach_all_configuration_menus() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ConfigurationMenus>());
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(600.), px(640.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:menu.start")?;
        app.type_text("id:menu.start", "x")?;
        for key in [
            "run_config.module",
            "run_config.product",
            "run_config.target",
            "run_config.mode",
            "run_config.ability",
            "run_config.deploy",
            "run_config.debug_type",
        ] {
            app.press_key("tab")?;
            app.press_key("return")?;
            app.wait_for(&format!("Choose {key}"))?;
            app.press_key("escape")?;
        }
        Ok(())
    }

    #[component]
    fn BackendHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        profiles::open();
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!("enabled={}", profiles::draft().config.debug_line)
            }))
            .child(text(|| {
                let c = profiles::draft().config;
                format!(
                    "instrumented={}",
                    c.sanitizer.is_some() && c.black_coverage && c.binxo
                )
            }))
            .child(pages::general())
            .child(pages::diagnostics())
    }

    fn start_backend_editor() -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<BackendHarness>());
        config.viewport = Size::new(px(920.), px(1620.));
        Headless::start(config).unwrap()
    }

    #[test]
    fn debug_line_only_appears_for_a_supported_backend() -> Result<(), String> {
        let mut app = start_backend_editor();
        app.wait_for("enabled=false")?;
        app.press("Hvigor")?;
        app.wait_for("Enable DebugLine")?;
        app.press("Enable DebugLine")?;
        app.wait_for("enabled=true")?;
        app.press("Arkdown")?;
        app.wait_for_gone("Enable DebugLine", Duration::from_secs(1))?;
        app.press("Hvigor")?;
        app.wait_for("Enable DebugLine")?;
        app.wait_for("enabled=true")
    }

    #[test]
    fn switching_the_backend_keeps_shared_fields_and_diagnostics() -> Result<(), String> {
        let mut app = start_backend_editor();
        let gone = Duration::from_secs(1);
        let sign = "Installation requires a signed package. If unchecked, the product and build tool determine whether to sign.";
        let saved = "Sanitizer, Black Coverage and BinXO settings are kept for Arkdown builds.";
        app.wait_for("Arkdown Build")?;
        app.press("Environment Variables")?;
        app.wait_for("Value")?;
        for label in ["Address Sanitizer", "Black Coverage", "BinXO Check"] {
            app.press(label)?;
        }
        app.wait_for("instrumented=true")?;
        app.press("Hvigor")?;
        app.wait_for("Hvigor Build")?;
        app.wait_for_gone("Arkdown Build", gone)?;
        app.wait_for("Value")?;
        app.wait_for(sign)?;
        app.wait_for_gone(saved, gone)?;
        app.wait_for("Select HWASan to use BinXO with Hvigor.")?;
        app.wait_for("Multi Thread Check")?;
        for label in ["Runtime Sanitization", "Black Coverage", "BinXO Check"] {
            app.wait_for(label)?;
        }
        app.press("HAR")?;
        app.wait_for(sign)?;
        app.wait_for("Require signed output")?;
        app.press("HAP")?;
        app.press("Use default")?;
        app.wait_for("Arkdown Build")?;
        app.wait_for_gone(saved, gone)?;
        app.wait_for("Address Sanitizer")?;
        app.wait_for("instrumented=true")
    }

    #[test]
    fn dialog_keeps_unsaved_edits_local_and_escape_discards_them() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ConfigurationHarness>());
        config.viewport = Size::new(px(1024.), px(710.));
        let mut app = Headless::start(config).expect("configurations");
        app.wait_for("Open")?;
        app.press("Open")?;
        app.wait_for("运行/调试配置")?;
        app.press("复制配置")?;
        app.wait_for("entry (2)")?;
        app.press("id:run_config.debugger")?;
        app.wait_for("调试类型")?;
        app.press("id:run_config.multi")?;
        app.wait_for("部署多个 HAP/HSP 包")?;
        app.press("id:run_config.diagnostics")?;
        app.wait_for("Ark 运行时检查")?;
        app.press("id:run_config.general")?;
        app.wait_for("HAR")?;
        app.press("HAR")?;
        app.wait_for_gone("安装选项", Duration::from_secs(1))?;
        app.press("HAP")?;
        app.wait_for("启动选项")?;
        app.clear("id:configuration-name")?;
        app.type_text("id:configuration-name", "entry")?;
        app.press("id:apply-profile")?;
        app.wait_for("配置名称不能为空或重复。")?;
        app.press("移除配置")?;
        app.press("新建配置")?;
        app.wait_for("id:run-config-add-App")?;
        app.press("id:run-config-add-App")?;
        app.wait_for("entry (2)")?;
        app.press("新建配置")?;
        app.wait_for("id:run-config-add-Compound")?;
        app.press("id:run-config-add-Compound")?;
        app.wait_for("Compound")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:configuration-name", Duration::from_secs(1))?;
        app.wait_for("Open")?;
        app.press("Open")?;
        app.wait_for("运行/调试配置")?;
        app.wait_for_gone("entry (2)", Duration::from_secs(1))
    }

    struct MemoryProjectService {
        saved: std::sync::Arc<std::sync::Mutex<Vec<open_deveco_core::RunConfigurations>>>,
    }

    impl open_deveco_core::ProjectService for MemoryProjectService {
        fn name(&self) -> &'static str {
            "memory-project"
        }
        fn detect_project(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            Ok(open_deveco_core::ProjectInfo {
                arkui_x: None,
                name: "Demo".into(),
                root: root.to_path_buf(),
                bundle_name: Some("com.example.demo".into()),
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(
            &self,
            _: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn list_project_files(
            &self,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<String> {
            Ok(String::new())
        }
        fn write_project_file(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn rename_project_file(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
            _: bool,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn index_resources(
            &self,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(open_deveco_core::ToolchainSettings::default())
        }
        fn save_toolchain_settings(
            &self,
            _: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(
            &self,
            _: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(open_deveco_core::ToolchainSettings::default())
        }
        fn watch_workspace(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_run_configurations(
            &self,
            _: &std::path::Path,
            profiles: &open_deveco_core::RunConfigurations,
        ) -> open_deveco_core::CoreResult<()> {
            self.saved.lock().unwrap().push(profiles.clone());
            Ok(())
        }
    }

    struct RestoreServices(open_deveco_core::AppServices);
    impl Drop for RestoreServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    fn install_memory_project() -> (
        RestoreServices,
        std::sync::Arc<std::sync::Mutex<Vec<open_deveco_core::RunConfigurations>>>,
    ) {
        let old = crate::services::app_services();
        let saved = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: std::sync::Arc::new(MemoryProjectService {
                saved: saved.clone(),
            }),
            ..old.clone()
        });
        (RestoreServices(old), saved)
    }

    #[component]
    fn DeployModeDialogHarness() -> impl IntoElement {
        untracked(|| {
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            let project = open_deveco_core::ProjectInfo {
                arkui_x: None,
                name: "Demo".into(),
                root: "demo".into(),
                bundle_name: Some("com.example.demo".into()),
                modules: vec![open_deveco_core::ModuleInfo {
                    name: "entry".into(),
                    kind: open_deveco_core::ModuleKind::Entry,
                    root: "entry".into(),
                    targets: vec![open_deveco_core::ModuleTargetInfo {
                        name: "default".into(),
                        apply_to_products: vec!["default".into()],
                    }],
                    abilities: vec!["EntryAbility".into()],
                    device_types: vec![],
                }],
                products: vec![open_deveco_core::ProductInfo {
                    name: "default".into(),
                    ..Default::default()
                }],
                build_modes: vec!["debug".into(), "release".into()],
            };
            let primary = open_deveco_core::RunConfiguration {
                name: "entry".into(),
                deployment: Deployment::InstallAndLaunch,
                install_args: vec!["-g".into()],
                launch_args: vec!["--ps".into(), "key".into(), "val".into()],
                ..Default::default()
            };
            profiles::seed_profiles_for_test(
                project,
                open_deveco_core::RunConfigurations {
                    items: vec![primary],
                    active: 0,
                },
            );
            profiles::open();
        });
        view().size_full().child(when(profiles::is_open, content))
    }

    #[test]
    fn launch_only_saves_despite_hidden_invalid_install_flags_and_focuses_on_return()
    -> Result<(), String> {
        let (_guard, saved) = install_memory_project();
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<DeployModeDialogHarness>());
        config.viewport = Size::new(px(960.), px(720.));
        let mut app = Headless::start(config).unwrap();
        let gone = Duration::from_secs(1);

        app.wait_for("id:run-config-install-flags")?;
        app.wait_for("id:run-config-launch-flags")?;
        assert!(!app.screen().enabled("id:apply-profile")?);

        app.clear("id:run-config-install-flags")?;
        app.type_text("id:run-config-install-flags", "-u 'unclosed")?;
        assert!(app.screen().enabled("id:apply-profile")?);
        app.press("id:apply-profile")?;
        app.wait_for("Close all quotes in Install Flags.")?;
        app.press_key("a")?;
        assert_eq!(
            app.screen().input_text("id:run-config-install-flags")?,
            Some("-u 'uncloseda")
        );
        app.press_key("backspace")?;
        assert_eq!(
            app.screen().input_text("id:run-config-install-flags")?,
            Some("-u 'unclosed")
        );

        app.press("id:run_config.deploy")?;
        app.wait_for("Launch installed app")?;
        app.press("Launch installed app")?;
        app.wait_for_gone("id:run-config-install-flags", gone)?;
        app.wait_for_gone("Installation Options", gone)?;
        app.wait_for_gone("id:run-config-error", gone)?;

        app.press("id:apply-profile")?;
        assert!(!app.screen().enabled("id:apply-profile")?);
        assert!(app.screen().layout("id:run-config-error")?.is_none());
        {
            let recorded = saved.lock().unwrap();
            assert_eq!(recorded.len(), 1);
            assert_eq!(recorded[0].items[0].deployment, Deployment::LaunchOnly);
            assert_eq!(recorded[0].items[0].install_args, vec!["-g"]);
        }

        app.press("id:run_config.deploy")?;
        app.wait_for("Default Ability")?;
        app.press("Default Ability")?;
        app.wait_for("id:run-config-install-flags")?;
        assert_eq!(
            app.screen().input_text("id:run-config-install-flags")?,
            Some("-u 'unclosed")
        );

        app.press("id:run_config.debugger")?;
        app.wait_for("id:run_config.port")?;
        app.press("id:ok-profile")?;
        app.wait_for("id:run-config-install-flags")?;
        app.wait_for("Close all quotes in Install Flags.")?;
        app.press_key("a")?;
        assert_eq!(
            app.screen().input_text("id:run-config-install-flags")?,
            Some("-u 'uncloseda")
        );

        app.clear("id:run-config-install-flags")?;
        app.type_text("id:run-config-install-flags", "-u 200")?;
        app.press("id:apply-profile")?;
        assert!(!app.screen().enabled("id:apply-profile")?);

        app.clear("id:run-config-install-flags")?;
        app.type_text("id:run-config-install-flags", "'still-bad")?;
        app.press("id:run_config.deploy")?;
        app.wait_for("Launch installed app")?;
        app.press("Launch installed app")?;
        app.wait_for_gone("id:run-config-install-flags", gone)?;

        app.press("id:ok-profile")?;
        app.wait_for_gone("id:ok-profile", gone)?;
        let recorded = saved.lock().unwrap();
        let last = recorded.last().unwrap();
        assert_eq!(last.items[0].deployment, Deployment::LaunchOnly);
        assert_eq!(last.items[0].install_args, vec!["-u", "200"]);
        Ok(())
    }

    #[test]
    fn install_only_saves_despite_hidden_invalid_launch_flags_and_preserves_draft()
    -> Result<(), String> {
        let (_guard, saved) = install_memory_project();
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<DeployModeDialogHarness>());
        config.viewport = Size::new(px(960.), px(720.));
        let mut app = Headless::start(config).unwrap();
        let gone = Duration::from_secs(1);

        app.wait_for("id:run-config-launch-flags")?;
        app.clear("id:run-config-launch-flags")?;
        app.type_text("id:run-config-launch-flags", "--ps 'unclosed")?;
        app.press("id:apply-profile")?;
        app.wait_for("Close all quotes in Launch flags.")?;
        app.press_key("a")?;
        assert_eq!(
            app.screen().input_text("id:run-config-launch-flags")?,
            Some("--ps 'uncloseda")
        );
        app.press_key("backspace")?;
        assert_eq!(
            app.screen().input_text("id:run-config-launch-flags")?,
            Some("--ps 'unclosed")
        );

        app.press("id:run_config.deploy")?;
        app.wait_for("Install only")?;
        app.press("Install only")?;
        app.wait_for_gone("id:run-config-launch-flags", gone)?;
        app.wait_for_gone("id:run-config-error", gone)?;

        app.press("id:apply-profile")?;
        assert!(!app.screen().enabled("id:apply-profile")?);
        assert!(app.screen().layout("id:run-config-error")?.is_none());
        {
            let recorded = saved.lock().unwrap();
            assert_eq!(recorded.len(), 1);
            assert_eq!(recorded[0].items[0].deployment, Deployment::InstallOnly);
            assert_eq!(recorded[0].items[0].launch_args, vec!["--ps", "key", "val"]);
        }

        app.press("id:run_config.deploy")?;
        app.wait_for("Default Ability")?;
        app.press("Default Ability")?;
        app.wait_for("id:run-config-launch-flags")?;
        assert_eq!(
            app.screen().input_text("id:run-config-launch-flags")?,
            Some("--ps 'unclosed")
        );

        app.clear("id:run-config-launch-flags")?;
        app.type_text("id:run-config-launch-flags", "--ps env next")?;
        app.press("id:ok-profile")?;
        app.wait_for_gone("id:ok-profile", gone)?;
        let recorded = saved.lock().unwrap();
        let last = recorded.last().unwrap();
        assert_eq!(last.items[0].deployment, Deployment::InstallAndLaunch);
        assert_eq!(last.items[0].launch_args, vec!["--ps", "env", "next"]);
        Ok(())
    }

    #[test]
    fn active_validation_switches_tab_expands_environment_and_focuses_field() -> Result<(), String>
    {
        let (_guard, _saved) = install_memory_project();
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<DeployModeDialogHarness>());
        config.viewport = Size::new(px(960.), px(520.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("id:run_config.debugger")?;
        app.press("id:run_config.debugger")?;
        app.wait_for("id:run_config.port")?;
        app.clear("id:run_config.port")?;

        app.press("id:run_config.general")?;
        app.wait_for("id:run-config-build-flags")?;
        app.press("id:apply-profile")?;
        app.wait_for("id:run_config.port")?;
        app.wait_for("Enter a port number between 1 and 65535.")?;
        let port_bounds = app.screen().layout("id:run_config.port")?.unwrap().bounds;
        assert!(
            port_bounds.origin.y >= px(0.)
                && port_bounds.origin.y + port_bounds.size.height <= px(520.)
        );
        app.press_key("8")?;
        assert_eq!(app.screen().input_text("id:run_config.port")?, Some("8"));

        app.clear("id:run_config.port")?;
        app.type_text("id:run_config.port", "8080")?;
        app.press("id:run_config.general")?;
        app.wait_for("Environment Variables")?;
        app.press("Environment Variables")?;
        app.wait_for("Add Variable")?;
        app.press("Add Variable")?;
        app.wait_for("id:run-config-env-key-0")?;
        app.press("Environment Variables")?;
        app.wait_for_gone("id:run-config-env-key-0", Duration::from_secs(1))?;

        app.press("id:apply-profile")?;
        app.wait_for("id:run-config-env-key-0")?;
        app.wait_for("Use unique, non-empty variable names with letters, digits and underscores.")?;
        app.press_key("a")?;
        assert_eq!(
            app.screen().input_text("id:run-config-env-key-0")?,
            Some("a")
        );
        Ok(())
    }

    #[component]
    fn WebViewDeployHarness() -> impl IntoElement {
        untracked(|| {
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            let project = open_deveco_core::ProjectInfo {
                arkui_x: None,
                name: "Demo".into(),
                root: "demo".into(),
                bundle_name: Some("com.example.demo".into()),
                modules: vec![open_deveco_core::ModuleInfo {
                    name: "entry".into(),
                    kind: open_deveco_core::ModuleKind::Entry,
                    root: "entry".into(),
                    targets: vec![open_deveco_core::ModuleTargetInfo {
                        name: "default".into(),
                        apply_to_products: vec!["default".into()],
                    }],
                    abilities: vec!["EntryAbility".into()],
                    device_types: vec![],
                }],
                products: vec![open_deveco_core::ProductInfo {
                    name: "default".into(),
                    ..Default::default()
                }],
                build_modes: vec!["debug".into(), "release".into()],
            };
            let primary = open_deveco_core::RunConfiguration {
                name: "entry".into(),
                deployment: Deployment::InstallAndLaunch,
                auto_webview: false,
                ..Default::default()
            };
            profiles::seed_profiles_for_test(
                project,
                open_deveco_core::RunConfigurations {
                    items: vec![primary],
                    active: 0,
                },
            );
            profiles::open();
        });
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("ReopenConfig", profiles::open))
            .child(when(profiles::is_open, content))
    }

    #[test]
    fn webview_option_follows_launch_only_install_only_and_theme_states() -> Result<(), String> {
        let tip = "Automatically forward WebView DevTools ports when launching this application.";
        let gone = Duration::from_secs(1);

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let (_guard, saved) = install_memory_project();
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<WebViewDeployHarness>());
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(960.), px(900.));
            let mut app = Headless::start(config).unwrap();

            app.wait_for("id:run-config-auto-webview")?;
            let initial = app
                .screen()
                .accessibility(Some("id:run-config-auto-webview"))?
                .ok_or_else(|| "auto webview checkbox accessibility should exist".to_owned())?;
            assert_eq!(initial.checked, Some(nsh_core::Checked::False));
            assert_eq!(initial.description.as_deref(), Some(tip));

            let idle_bg = app
                .screen()
                .view_style("id:run-config-auto-webview")?
                .unwrap()
                .background_color;
            app.hover("id:run-config-auto-webview")?;
            let hovered_bg = app
                .screen()
                .view_style("id:run-config-auto-webview")?
                .unwrap()
                .background_color;
            assert_ne!(idle_bg, hovered_bg);

            app.press("id:run-config-auto-webview")?;
            assert_eq!(
                app.screen()
                    .accessibility_state("id:run-config-auto-webview")?
                    .checked,
                Some(nsh_core::Checked::True)
            );
            app.press("id:apply-profile")?;
            assert!(saved.lock().unwrap().last().unwrap().items[0].auto_webview);

            // Switching to LaunchOnly hides Installation Options but keeps Auto WebView Debug
            // visible so users can inspect and turn it off before saving or launching.
            app.press("id:run_config.deploy")?;
            app.wait_for("Launch installed app")?;
            app.press("Launch installed app")?;
            app.wait_for_gone("Installation Options", gone)?;
            app.wait_for("id:run-config-auto-webview")?;
            assert_eq!(
                app.screen()
                    .accessibility_state("id:run-config-auto-webview")?
                    .checked,
                Some(nsh_core::Checked::True)
            );

            app.press("id:ok-profile")?;
            app.wait_for_gone("id:run-config-auto-webview", gone)?;
            app.press("ReopenConfig")?;
            app.wait_for("id:run-config-auto-webview")?;
            assert_eq!(
                app.screen()
                    .accessibility_state("id:run-config-auto-webview")?
                    .checked,
                Some(nsh_core::Checked::True)
            );

            app.press("id:run-config-auto-webview")?;
            assert_eq!(
                app.screen()
                    .accessibility_state("id:run-config-auto-webview")?
                    .checked,
                Some(nsh_core::Checked::False)
            );
            app.press("id:ok-profile")?;
            app.wait_for_gone("id:run-config-auto-webview", gone)?;
            {
                let recorded = saved.lock().unwrap();
                let last = recorded.last().unwrap();
                assert_eq!(last.items[0].deployment, Deployment::LaunchOnly);
                assert!(!last.items[0].auto_webview);
            }

            // Switching to InstallOnly shows Installation Options and hides launch-only WebView.
            app.press("ReopenConfig")?;
            app.wait_for("id:run-config-auto-webview")?;
            app.press("id:run_config.deploy")?;
            app.wait_for("Install only")?;
            app.press("Install only")?;
            app.wait_for("Installation Options")?;
            app.wait_for_gone("id:run-config-auto-webview", gone)?;
            app.wait_for_gone("id:run-config-launch-flags", gone)?;

            app.press_key("escape")?;
            app.wait_for_gone("Installation Options", gone)?;
        }
        Ok(())
    }

    #[test]
    fn rename_duplicate_sort_and_remove_preserve_and_isolate_pinned_state() -> Result<(), String> {
        let (_guard, saved) = install_memory_project();
        let gone = Duration::from_secs(1);

        #[component]
        fn PinnedEditorHarness() -> impl IntoElement {
            untracked(|| {
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                let project = open_deveco_core::ProjectInfo {
                    arkui_x: None,
                    name: "Demo".into(),
                    root: std::env::temp_dir().join("open-deveco-test-pinned-editor"),
                    bundle_name: Some("com.example.demo".into()),
                    modules: vec![open_deveco_core::ModuleInfo {
                        name: "entry".into(),
                        kind: open_deveco_core::ModuleKind::Entry,
                        root: std::env::temp_dir()
                            .join("open-deveco-test-pinned-editor")
                            .join("entry"),
                        targets: vec![open_deveco_core::ModuleTargetInfo {
                            name: "default".into(),
                            apply_to_products: vec!["default".into()],
                        }],
                        abilities: vec!["EntryAbility".into()],
                        device_types: vec![],
                    }],
                    products: vec![open_deveco_core::ProductInfo {
                        name: "default".into(),
                        ..Default::default()
                    }],
                    build_modes: vec!["debug".into(), "release".into()],
                };
                let cfg = |name: &str, pinned: bool| open_deveco_core::RunConfiguration {
                    name: name.into(),
                    pinned,
                    ..Default::default()
                };
                profiles::seed_profiles_for_test(
                    project,
                    open_deveco_core::RunConfigurations {
                        items: vec![cfg("Alpha", true), cfg("Beta", false), cfg("Gamma", false)],
                        active: 1,
                    },
                );
                profiles::open();
            });
            view().size_full().child(when(profiles::is_open, content))
        }

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PinnedEditorHarness>());
        config.viewport = Size::new(px(960.), px(720.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("id:configuration-name")?;
        app.wait_for("id:run-config-row-pinned.0")?;
        assert!(app.screen().layout("id:run-config-row-pinned.1")?.is_none());
        assert!(app.screen().layout("id:run-config-row-pinned.2")?.is_none());

        // Select pinned Alpha, rename it, duplicate it (copy clears pinned), sort rows,
        // and remove unpinned Beta cleanly without leaking pinned state to neighbors.
        app.press("Alpha")?;
        assert_eq!(
            app.screen().input_text("id:configuration-name")?,
            Some("Alpha")
        );
        app.clear("id:configuration-name")?;
        app.type_text("id:configuration-name", "Zeta")?;
        app.press("Copy Configuration")?;
        app.wait_for("Zeta (2)")?;
        app.press("Sort by Name")?;
        app.wait_for("id:run-config-row-pinned.2")?;
        assert!(app.screen().layout("id:run-config-row-pinned.0")?.is_none());
        app.press("Beta")?;
        app.press("Remove Configuration")?;
        app.wait_for_gone("Beta", gone)?;
        app.press("id:ok-profile")?;
        app.wait_for_gone("id:configuration-name", gone)?;

        let persisted = saved.lock().unwrap();
        let last = persisted.last().expect("saved profiles");
        let summary: Vec<_> = last
            .items
            .iter()
            .map(|c| (c.name.as_str(), c.pinned))
            .collect();
        assert_eq!(
            summary,
            vec![("Gamma", false), ("Zeta", true), ("Zeta (2)", false)]
        );
        Ok(())
    }

    #[test]
    fn plugin_run_configuration_creates_validates_and_matches_runnable_in_headless()
    -> Result<(), String> {
        use open_deveco_core::plugin::{
            Catalog, Extension, POINT_RUN_CONFIGURATION_TYPE, PluginInfo, PluginService, Request,
            Response,
        };
        struct MockPlugins(Catalog);
        impl PluginService for MockPlugins {
            fn catalog(&self) -> std::sync::Arc<Catalog> {
                std::sync::Arc::new(self.0.clone())
            }
            fn invoke(&self, _request: Request) -> Result<Response, String> {
                Ok(Response {
                    data: serde_json::json!({
                        "valid": true,
                        "errors": [],
                        "logs": ["ran plugin task"],
                        "summary": "Verified 1 target",
                        "exit_code": 0
                    }),
                    ..Default::default()
                })
            }
        }
        let (_guard, saved) = install_memory_project();
        let current = crate::services::app_services();
        crate::services::set_app_services(open_deveco_core::AppServices {
            plugins: std::sync::Arc::new(MockPlugins(Catalog {
                generation: 1,
                plugins: vec![PluginInfo {
                    id: "custom.runner".into(),
                    enabled: true,
                    permissions: vec!["extension.run.configurationType".into()],
                    ..Default::default()
                }],
                extensions: vec![Extension {
                    id: "custom.runner.ark".into(),
                    plugin_id: "custom.runner".into(),
                    point: POINT_RUN_CONFIGURATION_TYPE.into(),
                    version: 1,
                    executable: true,
                    config: serde_json::json!({
                        "type_id": "ark-custom",
                        "title": "Custom Ark Script",
                        "runnable_kinds": ["custom.script"],
                        "fields": [
                            { "key": "script", "label": "Script Path", "kind": "path", "required": true, "default": "scripts/run.ets" }
                        ]
                    }),
                }],
                ..Default::default()
            })),
            ..current
        });

        #[component]
        fn PluginConfigHarness() -> impl IntoElement {
            untracked(|| {
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                let project = open_deveco_core::ProjectInfo {
                    arkui_x: None,
                    name: "Demo".into(),
                    root: std::env::temp_dir().join("open-deveco-test-plugin-cfg"),
                    bundle_name: Some("com.example.demo".into()),
                    modules: vec![open_deveco_core::ModuleInfo {
                        name: "entry".into(),
                        kind: open_deveco_core::ModuleKind::Entry,
                        root: std::env::temp_dir()
                            .join("open-deveco-test-plugin-cfg")
                            .join("entry"),
                        targets: vec![open_deveco_core::ModuleTargetInfo {
                            name: "default".into(),
                            apply_to_products: vec!["default".into()],
                        }],
                        abilities: vec!["EntryAbility".into()],
                        device_types: vec![],
                    }],
                    products: vec![open_deveco_core::ProductInfo {
                        name: "default".into(),
                        ..Default::default()
                    }],
                    build_modes: vec!["debug".into(), "release".into()],
                };
                profiles::seed_profiles_for_test(
                    project,
                    open_deveco_core::RunConfigurations {
                        items: vec![open_deveco_core::RunConfiguration::default()],
                        active: 0,
                    },
                );
                profiles::open();
            });
            view().size_full().child(when(profiles::is_open, content))
        }

        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<PluginConfigHarness>());
        cfg.viewport = Size::new(px(960.), px(720.));
        let mut app = Headless::start(cfg).unwrap();

        app.wait_for("Add Configuration")?;
        app.press("Add Configuration")?;
        app.wait_for("id:run-config-add-plugin.custom.runner.ark")?;
        app.press("id:run-config-add-plugin.custom.runner.ark")?;
        app.wait_for("id:run-config-plugin-field.script")?;
        app.clear("id:run-config-plugin-field.script")?;
        app.press("id:apply-profile")?;
        app.wait_for("id:run-config-error")?;
        app.type_text("id:run-config-plugin-field.script", "scripts/custom.ets")?;
        app.press("id:run-config-plugin-validate")?;
        app.wait_for("Verified 1 target")?;
        app.clear("id:run-config-plugin-field.script")?;
        app.wait_for_gone("Verified 1 target", Duration::from_secs(1))?;
        app.type_text("id:run-config-plugin-field.script", "scripts/custom.ets")?;
        app.press("id:ok-profile")?;
        app.wait_for_gone("id:run-config-plugin-field.script", Duration::from_secs(1))?;

        let persisted = saved.lock().unwrap();
        let last = persisted.last().expect("saved profiles");
        let plugin_cfg = last
            .items
            .iter()
            .find(|c| c.kind == open_deveco_core::RunConfigurationKind::Plugin)
            .expect("persisted plugin config");
        assert_eq!(plugin_cfg.plugin_type, "custom.runner.ark");
        assert_eq!(
            plugin_cfg.plugin_fields.get("script").map(String::as_str),
            Some("scripts/custom.ets")
        );
        Ok(())
    }
    #[component]
    fn AttachProcessConfigHarness() -> impl IntoElement {
        untracked(|| {
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            let project = open_deveco_core::ProjectInfo {
                arkui_x: None,
                name: "Demo".into(),
                root: std::env::temp_dir().join("open-deveco-test-attach-cfg"),
                bundle_name: Some("com.example.app".into()),
                modules: vec![open_deveco_core::ModuleInfo {
                    name: "entry".into(),
                    kind: open_deveco_core::ModuleKind::Entry,
                    root: std::env::temp_dir()
                        .join("open-deveco-test-attach-cfg")
                        .join("entry"),
                    targets: vec![open_deveco_core::ModuleTargetInfo {
                        name: "default".into(),
                        apply_to_products: vec!["default".into()],
                    }],
                    abilities: vec!["EntryAbility".into()],
                    device_types: vec!["phone".into()],
                }],
                products: vec![open_deveco_core::ProductInfo {
                    name: "default".into(),
                    bundle_name: Some("com.example.app".into()),
                    ..Default::default()
                }],
                build_modes: vec!["debug".into(), "release".into()],
            };
            let attach = open_deveco_core::RunConfiguration {
                name: "Attach Workers".into(),
                kind: open_deveco_core::RunConfigurationKind::Attach,
                ..Default::default()
            };
            profiles::seed_profiles_for_test(
                project,
                open_deveco_core::RunConfigurations {
                    items: vec![attach],
                    active: 0,
                },
            );
        });
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("OpenConfig", profiles::open))
            .child(when(profiles::is_open, content))
    }

    #[test]
    fn attach_process_persists_across_save_and_reopen() -> Result<(), String> {
        let (_guard, saved) = install_memory_project();
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<AttachProcessConfigHarness>());
        config.viewport = Size::new(px(960.), px(720.));
        let mut app = Headless::start(config).unwrap();
        let gone = Duration::from_secs(1);

        app.wait_for("OpenConfig")?;
        app.press("OpenConfig")?;
        app.wait_for("id:run-config-attach-process")?;
        assert_eq!(
            app.screen().input_text("id:run-config-attach-process")?,
            Some("")
        );
        app.type_text("id:run-config-attach-process", "com.example.worker")?;
        app.press("id:ok-profile")?;
        app.wait_for_gone("id:run-config-attach-process", gone)?;
        assert_eq!(
            saved.lock().unwrap().last().unwrap().items[0].attach_process,
            "com.example.worker"
        );

        app.press("OpenConfig")?;
        app.wait_for("id:run-config-attach-process")?;
        assert_eq!(
            app.screen().input_text("id:run-config-attach-process")?,
            Some("com.example.worker")
        );
        app.clear("id:run-config-attach-process")?;
        app.press("id:ok-profile")?;
        app.wait_for_gone("id:run-config-attach-process", gone)?;
        assert_eq!(
            saved.lock().unwrap().last().unwrap().items[0].attach_process,
            ""
        );
        Ok(())
    }

    #[component]
    fn KindSpecificConfigHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        untracked(|| {
            let module =
                |name: &str, kind: open_deveco_core::ModuleKind| open_deveco_core::ModuleInfo {
                    name: name.into(),
                    kind,
                    root: format!("demo/{name}").into(),
                    targets: vec![open_deveco_core::ModuleTargetInfo {
                        name: "default".into(),
                        apply_to_products: vec!["default".into()],
                    }],
                    abilities: vec!["EntryAbility".into()],
                    device_types: vec!["phone".into()],
                };
            let project = open_deveco_core::ProjectInfo {
                arkui_x: None,
                name: "Demo".into(),
                root: "demo".into(),
                bundle_name: Some("com.example.demo".into()),
                modules: vec![
                    module("entry", open_deveco_core::ModuleKind::Entry),
                    module("feature", open_deveco_core::ModuleKind::Feature),
                ],
                products: vec![open_deveco_core::ProductInfo {
                    name: "default".into(),
                    bundle_name: Some("com.example.demo".into()),
                    ..Default::default()
                }],
                build_modes: vec!["debug".into(), "release".into()],
            };
            let entry = open_deveco_core::RunConfiguration {
                name: "entry".into(),
                kind: open_deveco_core::RunConfigurationKind::App,
                module_name: "entry".into(),
                product_name: "default".into(),
                target_name: "default".into(),
                build_mode: open_deveco_core::BuildMode::Debug,
                target: BuildTarget::Hap,
                sign: true,
                extra_args: vec!["--app".into()],
                environment: vec![("APP_KEY".into(), "1".into())],
                deployment: Deployment::InstallAndLaunch,
                auto_webview: true,
                multi_deploy: true,
                install_args: vec!["-g".into()],
                launch_args: vec!["--ps".into(), "env".into(), "prod".into()],
                specified_ability: true,
                ability_name: "EntryAbility".into(),
                debugger: open_deveco_core::DebuggerType::Native,
                lldb_port: 4321,
                show_globals: true,
                multi_thread_check: true,
                enhanced_error: true,
                black_coverage: true,
                before_launch: vec![open_deveco_core::BeforeLaunchStep::SyncProject],
                sync_before_build: true,
                activate_output: true,
                show_before_launch: true,
                allow_multiple: true,
                ..Default::default()
            };
            let feature = open_deveco_core::RunConfiguration {
                name: "feature".into(),
                module_name: "feature".into(),
                product_name: "default".into(),
                target_name: "default".into(),
                ..Default::default()
            };
            profiles::seed_profiles_for_test(
                project,
                open_deveco_core::RunConfigurations {
                    items: vec![entry, feature],
                    active: 0,
                },
            );
            profiles::open();
        });
        view()
            .size_full()
            .flex_col()
            .child(when(profiles::is_open, content))
    }

    #[test]
    fn kind_switch_shows_relevant_controls_tabs_and_preserves_app_values() -> Result<(), String> {
        let (_guard, _saved) = install_memory_project();
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<KindSpecificConfigHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1000.), px(1700.));
        let mut app = Headless::start(config).unwrap();
        let gone = Duration::from_secs(1);

        app.wait_for("id:run-config-install-flags")?;
        app.wait_for("id:run-config-launch-flags")?;
        app.wait_for("id:run-config-auto-webview")?;
        app.wait_for("id:run-config-sign")?;
        app.wait_for("id:run_config.deploy")?;
        app.wait_for("id:run_config.ability")?;
        app.wait_for("id:run_config.module")?;
        app.wait_for("id:run_config.product")?;
        app.wait_for("id:run_config.target")?;
        app.wait_for("id:run_config.mode")?;
        for tab in [
            "id:run_config.debugger",
            "id:run_config.multi",
            "id:run_config.diagnostics",
        ] {
            app.wait_for(tab)?;
        }
        assert_eq!(
            app.screen().input_text("id:run-config-install-flags")?,
            Some("-g")
        );
        assert_eq!(
            app.screen().input_text("id:run-config-launch-flags")?,
            Some("--ps env prod")
        );
        assert_eq!(
            app.screen().input_text("id:run-config-build-flags")?,
            Some("--app")
        );

        // Attach shows only process, shared product and debugger pages.
        app.press("id:run-config-kind-Attach")?;
        app.wait_for("id:run-config-attach-process")?;
        for hidden in [
            "id:run-config-install-flags",
            "id:run-config-launch-flags",
            "id:run-config-auto-webview",
            "id:run-config-sign",
            "id:run-config-build-flags",
            "id:run_config.deploy",
            "id:run_config.ability",
            "id:run_config.module",
            "id:run_config.target",
            "id:run_config.mode",
            "id:before-launch-add",
        ] {
            app.wait_for_gone(hidden, gone)?;
        }
        app.wait_for("id:run_config.show_before_launch")?;
        app.wait_for("id:run_config.product")?;
        app.wait_for("id:run_config.debugger")?;
        app.wait_for_gone("id:run_config.multi", gone)?;
        app.wait_for_gone("id:run_config.diagnostics", gone)?;
        app.type_text("id:run-config-attach-process", "com.example.worker")?;
        app.press("id:run_config.debugger")?;
        app.wait_for("id:run_config.port")?;
        assert_eq!(app.screen().input_text("id:run_config.port")?, Some("4321"));
        app.press("id:run_config.general")?;
        app.wait_for("id:run-config-attach-process")?;

        // Compound has only its target list and the general tab.
        app.press("id:run-config-kind-Compound")?;
        app.wait_for("Configurations to Launch")?;
        for hidden in [
            "id:run-config-attach-process",
            "id:run-config-install-flags",
            "id:run-config-launch-flags",
            "id:run-config-auto-webview",
            "id:run-config-sign",
            "id:run-config-build-flags",
            "id:run_config.deploy",
            "id:run_config.ability",
            "id:run_config.module",
            "id:run_config.product",
            "id:run_config.target",
            "id:run_config.mode",
            "id:run_config.debugger",
            "id:run_config.multi",
            "id:run_config.diagnostics",
            "id:before-launch-add",
        ] {
            app.wait_for_gone(hidden, gone)?;
        }
        app.wait_for("id:run_config.show_before_launch")?;

        // Hvigor Task keeps build identity, options, environment and
        // diagnostics, but drops deployment, launch and debugger controls.
        app.press("id:run-config-kind-HvigorTask")?;
        app.wait_for("id:run-config-hvigor-task")?;
        for hidden in [
            "id:run-config-install-flags",
            "id:run-config-launch-flags",
            "id:run-config-auto-webview",
            "id:run-config-sign",
            "id:run_config.deploy",
            "id:run_config.ability",
            "id:run_config.debugger",
            "id:run_config.multi",
        ] {
            app.wait_for_gone(hidden, gone)?;
        }
        for shown in [
            "id:run_config.module",
            "id:run_config.product",
            "id:run_config.target",
            "id:run_config.mode",
            "id:run-config-build-flags",
            "id:run_config.diagnostics",
            "id:before-launch-add",
        ] {
            app.wait_for(shown)?;
        }
        app.type_text("id:run-config-hvigor-task", "assembleHap")?;
        app.press("id:run_config.diagnostics")?;
        app.wait_for("Runtime Sanitization")?;
        app.wait_for("Black Coverage")?;
        app.wait_for_gone("Ark Runtime Check", gone)?;
        app.press("id:run_config.general")?;
        app.wait_for("id:run-config-hvigor-task")?;

        // Returning to App restores the application form and draft values.
        app.press("id:run-config-kind-App")?;
        app.wait_for("id:run-config-install-flags")?;
        for shown in [
            "id:run-config-launch-flags",
            "id:run-config-auto-webview",
            "id:run-config-sign",
            "id:run_config.deploy",
            "id:run_config.ability",
            "id:run_config.module",
            "id:run_config.product",
            "id:run_config.target",
            "id:run_config.mode",
            "id:run_config.debugger",
            "id:run_config.multi",
            "id:run_config.diagnostics",
        ] {
            app.wait_for(shown)?;
        }
        app.wait_for_gone("id:run-config-hvigor-task", gone)?;
        app.wait_for_gone("id:run-config-attach-process", gone)?;
        assert_eq!(
            app.screen().input_text("id:run-config-install-flags")?,
            Some("-g")
        );
        assert_eq!(
            app.screen().input_text("id:run-config-launch-flags")?,
            Some("--ps env prod")
        );
        assert_eq!(
            app.screen().input_text("id:run-config-build-flags")?,
            Some("--app")
        );

        // Kind-specific draft values also survive switching away and back.
        app.press("id:run-config-kind-Attach")?;
        app.wait_for("id:run-config-attach-process")?;
        assert_eq!(
            app.screen().input_text("id:run-config-attach-process")?,
            Some("com.example.worker")
        );
        app.press("id:run-config-kind-HvigorTask")?;
        app.wait_for("id:run-config-hvigor-task")?;
        assert_eq!(
            app.screen().input_text("id:run-config-hvigor-task")?,
            Some("assembleHap")
        );
        Ok(())
    }

    #[test]
    fn focus_output_is_independent_and_persisted_with_activate_off_behavior() -> Result<(), String>
    {
        let (_guard, saved) = install_memory_project();

        #[component]
        fn OutputFocusHarness() -> impl IntoElement {
            untracked(|| {
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                let project = open_deveco_core::ProjectInfo {
                    arkui_x: None,
                    name: "Demo".into(),
                    root: "demo".into(),
                    bundle_name: Some("com.example.demo".into()),
                    modules: vec![open_deveco_core::ModuleInfo {
                        name: "entry".into(),
                        kind: open_deveco_core::ModuleKind::Entry,
                        root: "entry".into(),
                        targets: vec![open_deveco_core::ModuleTargetInfo {
                            name: "default".into(),
                            apply_to_products: vec!["default".into()],
                        }],
                        abilities: vec!["EntryAbility".into()],
                        device_types: vec![],
                    }],
                    products: vec![open_deveco_core::ProductInfo {
                        name: "default".into(),
                        ..Default::default()
                    }],
                    build_modes: vec!["debug".into(), "release".into()],
                };
                profiles::seed_profiles_for_test(
                    project,
                    open_deveco_core::RunConfigurations {
                        items: vec![open_deveco_core::RunConfiguration::default()],
                        active: 0,
                    },
                );
                profiles::open();
            });
            view().size_full().child(when(profiles::is_open, content))
        }

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<OutputFocusHarness>());
        config.viewport = Size::new(px(960.), px(1500.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("id:run_config.activate")?;
        app.wait_for("id:run_config.focus")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:run_config.activate")?
                .checked,
            Some(nsh_core::Checked::True)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("id:run_config.focus")?
                .checked,
            Some(nsh_core::Checked::False)
        );
        assert!(app.screen().enabled("id:run_config.focus")?);

        app.press("id:run_config.focus")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:run_config.focus")?
                .checked,
            Some(nsh_core::Checked::True)
        );
        app.press("id:run_config.activate")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:run_config.activate")?
                .checked,
            Some(nsh_core::Checked::False)
        );
        assert!(app.screen().enabled("id:run_config.focus")?);
        app.wait_until(
            "focus behavior is clarified when activation is off",
            Duration::from_secs(2),
            |screen| {
                screen
                    .texts()
                    .iter()
                    .any(|text| text.contains("Focus tool window still shows the output window"))
            },
        )?;
        app.press("id:apply-profile")?;
        app.wait_until(
            "activate/focus are persisted",
            Duration::from_secs(2),
            |_| {
                let recorded = saved.lock().unwrap();
                recorded.len() == 1
                    && !recorded[0].items[0].activate_output
                    && recorded[0].items[0].focus_output
            },
        )?;

        app.press("id:run_config.activate")?;
        app.press("id:apply-profile")?;
        app.wait_until(
            "both tool window choices persist",
            Duration::from_secs(2),
            |_| {
                let recorded = saved.lock().unwrap();
                recorded.len() == 2
                    && recorded[1].items[0].activate_output
                    && recorded[1].items[0].focus_output
            },
        )?;
        Ok(())
    }

    #[derive(Default)]
    struct ConfirmationBackend {
        builds: std::sync::atomic::AtomicUsize,
        syncs: std::sync::atomic::AtomicUsize,
        installs: std::sync::atomic::AtomicUsize,
        launches: std::sync::atomic::AtomicUsize,
        sessions: std::sync::atomic::AtomicUsize,
        launch_configs: std::sync::Mutex<Vec<open_deveco_core::LaunchConfig>>,
        build_requests: std::sync::Mutex<Vec<open_deveco_core::BuildRequest>>,
    }

    impl open_deveco_core::BuildService for ConfirmationBackend {
        fn name(&self) -> &'static str {
            "confirmation-fixture"
        }
        fn sync_project(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<()> {
            self.syncs
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }
        fn build(
            &self,
            _: &std::path::Path,
            target: BuildTarget,
            sign: bool,
        ) -> open_deveco_core::CoreResult<open_deveco_core::BuildArtifact> {
            self.builds
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(open_deveco_core::BuildArtifact {
                target,
                output_path: "entry-signed.hap".into(),
                signed: sign,
            })
        }
        fn run_build(
            &self,
            req: &open_deveco_core::BuildRequest,
        ) -> open_deveco_core::CoreResult<open_deveco_core::BuildReport> {
            self.builds
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.build_requests.lock().unwrap().push(req.clone());
            let target = req.target.unwrap_or(BuildTarget::Hap);
            Ok(open_deveco_core::BuildReport {
                success: true,
                artifact: Some(open_deveco_core::BuildArtifact {
                    target,
                    output_path: "entry-signed.hap".into(),
                    signed: true,
                }),
                ..Default::default()
            })
        }
    }

    impl open_deveco_core::DeviceService for ConfirmationBackend {
        fn name(&self) -> &'static str {
            "confirmation-fixture"
        }
        fn list_devices(&self) -> open_deveco_core::CoreResult<Vec<open_deveco_core::DeviceInfo>> {
            Ok(Vec::new())
        }
        fn install_package(
            &self,
            _: &str,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            self.installs
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }
        fn launch_ability(
            &self,
            config: &open_deveco_core::LaunchConfig,
        ) -> open_deveco_core::CoreResult<String> {
            self.launches
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.launch_configs.lock().unwrap().push(config.clone());
            Ok("ability started".into())
        }
        fn resolve_pid(&self, _: &str, _: &str) -> open_deveco_core::CoreResult<Option<u32>> {
            Ok(Some(42))
        }
        fn start_hilog(&self, _: &str, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
    }

    impl open_deveco_core::DapService for ConfirmationBackend {
        fn name(&self) -> &'static str {
            "confirmation-fixture"
        }
        fn start_session(
            &self,
            _: open_deveco_core::DebugSessionConfig,
        ) -> open_deveco_core::CoreResult<open_deveco_core::DebugSessionHandle> {
            let n = self
                .sessions
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                + 1;
            Ok(open_deveco_core::DebugSessionHandle {
                session_id: format!("session-{n}"),
            })
        }
        fn stop_session(
            &self,
            _: &open_deveco_core::DebugSessionHandle,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
    }

    fn install_confirmation_services() -> (
        RestoreServices,
        std::sync::Arc<ConfirmationBackend>,
        std::sync::Arc<std::sync::Mutex<Vec<open_deveco_core::RunConfigurations>>>,
    ) {
        let old = crate::services::app_services();
        let saved = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let backend = std::sync::Arc::new(ConfirmationBackend::default());
        crate::services::set_app_services(open_deveco_core::AppServices {
            project: std::sync::Arc::new(MemoryProjectService {
                saved: saved.clone(),
            }),
            build: backend.clone(),
            device: backend.clone(),
            dap: backend.clone(),
            ..old.clone()
        });
        (RestoreServices(old), backend, saved)
    }

    fn confirmation_project() -> open_deveco_core::ProjectInfo {
        open_deveco_core::ProjectInfo {
            arkui_x: None,
            name: "Demo".into(),
            root: "demo".into(),
            bundle_name: Some("com.example.demo".into()),
            modules: vec![open_deveco_core::ModuleInfo {
                name: "entry".into(),
                kind: open_deveco_core::ModuleKind::Entry,
                root: "entry".into(),
                targets: vec![open_deveco_core::ModuleTargetInfo {
                    name: "default".into(),
                    apply_to_products: vec!["default".into()],
                }],
                abilities: vec!["EntryAbility".into()],
                device_types: vec![],
            }],
            products: vec![open_deveco_core::ProductInfo {
                name: "default".into(),
                ..Default::default()
            }],
            build_modes: vec!["debug".into(), "release".into()],
        }
    }

    fn wait_counter(
        counter: &std::sync::atomic::AtomicUsize,
        expected: usize,
        what: &str,
    ) -> Result<(), String> {
        let deadline = std::time::Instant::now() + Duration::from_secs(4);
        loop {
            let current = counter.load(std::sync::atomic::Ordering::Relaxed);
            if current >= expected {
                return Ok(());
            }
            if std::time::Instant::now() >= deadline {
                return Err(format!("timed out waiting for {what}: got {current}"));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn confirmation_status() -> String {
        format!(
            "open={} pending={} active={} busy={} run={} debug={} err={}",
            profiles::is_open(),
            match profiles::pending_launch_intent() {
                Some(profiles::LaunchIntent::Run) => "Run",
                Some(profiles::LaunchIntent::Debug) => "Debug",
                None => "none",
            },
            profiles::active_name(),
            store::build_busy(),
            store::run_output::tabs().len(),
            store::debug_sessions::tabs().len(),
            profiles::error().unwrap_or_default()
        )
    }

    #[component]
    fn ConfirmationHarness() -> impl IntoElement {
        let origin = element_ref();
        untracked(|| {
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            crate::plugins::initialize();
            crate::store::seed_plugin_editor();
            let project = confirmation_project();
            let options =
                |name: &str, show: bool, args: &[&str]| open_deveco_core::RunConfiguration {
                    name: name.into(),
                    module_name: "entry".into(),
                    product_name: "default".into(),
                    target_name: "default".into(),
                    ability_name: "EntryAbility".into(),
                    show_before_launch: show,
                    sync_before_build: show,
                    launch_args: args.iter().map(|arg| (*arg).into()).collect(),
                    ..Default::default()
                };
            profiles::seed_profiles_for_test(
                project,
                open_deveco_core::RunConfigurations {
                    items: vec![
                        options("entry", true, &["--entry"]),
                        options("second", true, &["--second"]),
                    ],
                    active: 0,
                },
            );
            profiles::seed_devices_for_test(
                vec![open_deveco_core::DeviceInfo {
                    id: "phone".into(),
                    name: "phone".into(),
                    state: open_deveco_core::DeviceState::Online,
                    is_emulator: false,
                }],
                "phone",
            );
        });
        let _timer = set_interval(Duration::from_millis(20), store::poll_runtime_streams);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .flex_wrap()
                    .child(
                        crate::controls::text_field_with_ref(origin)
                            .test_id("confirm-origin")
                            .auto_focus(true)
                            .w(px(120.)),
                    )
                    .child(
                        crate::controls::primary_button("Run active", store::trigger_run)
                            .test_id("confirm-run"),
                    )
                    .child(
                        crate::controls::primary_button("Run twice", || {
                            store::trigger_run();
                            store::trigger_run();
                        })
                        .test_id("confirm-run-twice"),
                    )
                    .child(
                        crate::controls::primary_button("Run second", || {
                            store::run_config(1);
                        })
                        .test_id("confirm-run-second"),
                    )
                    .child(
                        crate::controls::primary_button("Debug active", store::trigger_debug)
                            .test_id("confirm-debug"),
                    )
                    .child(
                        crate::controls::primary_button("Open config", profiles::open)
                            .test_id("confirm-open"),
                    ),
            )
            .child(text(confirmation_status).test_id("confirm-status"))
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(when(profiles::is_open, content)),
            )
    }

    fn start_confirmation_harness() -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ConfirmationHarness>());
        config.viewport = Size::new(px(1000.), px(1700.));
        Headless::start(config).unwrap()
    }

    #[test]
    fn show_before_launch_checkbox_is_visible_defaults_off_and_persists() -> Result<(), String> {
        let (_restore, _backend, saved) = install_confirmation_services();

        #[component]
        fn OffHarness() -> impl IntoElement {
            untracked(|| {
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                profiles::seed_profiles_for_test(
                    confirmation_project(),
                    open_deveco_core::RunConfigurations {
                        items: vec![open_deveco_core::RunConfiguration {
                            name: "entry".into(),
                            ..Default::default()
                        }],
                        active: 0,
                    },
                );
            });
            view()
                .size_full()
                .flex_col()
                .child(text(|| {
                    format!("show={}", profiles::draft().config.show_before_launch)
                }))
                .child(
                    crate::controls::primary_button("Open config", profiles::open)
                        .test_id("confirm-open"),
                )
                .child(
                    view()
                        .flex_1()
                        .min_h(px(0.))
                        .child(when(profiles::is_open, content)),
                )
        }

        let mut app = Headless::start({
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<OffHarness>());
            config.viewport = Size::new(px(1000.), px(1700.));
            config
        })
        .unwrap();
        app.wait_for("id:confirm-open")?;
        app.press("id:confirm-open")?;
        app.wait_for("id:run_config.show_before_launch")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:run_config.show_before_launch")?
                .checked,
            Some(nsh_core::Checked::False)
        );
        app.press("id:run_config.show_before_launch")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:run_config.show_before_launch")?
                .checked,
            Some(nsh_core::Checked::True)
        );
        app.press("id:ok-profile")?;
        app.wait_until(
            "show page option is persisted per configuration",
            Duration::from_secs(2),
            |_| {
                saved
                    .lock()
                    .unwrap()
                    .last()
                    .is_some_and(|profiles| profiles.items[0].show_before_launch)
            },
        )
    }

    #[test]
    fn confirmation_cancels_cleanly_validates_and_launches_confirmed_parameters_once()
    -> Result<(), String> {
        let (_restore, backend, saved) = install_confirmation_services();
        let mut app = start_confirmation_harness();
        let gone = Duration::from_secs(2);

        app.wait_for("id:confirm-origin")?;
        app.type_text("id:confirm-origin", "a")?;
        app.wait_for("text:/open=false pending=none/")?;

        // Cancel discards the pending launch and restores editor focus.
        app.press("id:confirm-run")?;
        app.wait_for("id:ok-profile")?;
        app.wait_for("text:/open=true pending=Run/")?;
        assert_eq!(backend.builds.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert_eq!(backend.syncs.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert_eq!(
            backend.installs.load(std::sync::atomic::Ordering::Relaxed),
            0
        );
        assert_eq!(
            backend.launches.load(std::sync::atomic::Ordering::Relaxed),
            0
        );
        app.press("id:cancel-profile")?;
        app.wait_for_gone("id:ok-profile", gone)?;
        app.wait_for("text:/open=false pending=none/")?;
        assert_eq!(backend.builds.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert_eq!(
            backend.launches.load(std::sync::atomic::Ordering::Relaxed),
            0
        );
        app.press_key("b")?;
        assert_eq!(
            app.screen().input_text("id:confirm-origin")?,
            Some("ab"),
            "focus should return to the editor after closing the confirmation page"
        );

        // Repeated launch clicks share one confirmation page; validation errors
        // keep it open, then confirmation launches once with edited parameters.
        app.press("id:confirm-run-twice")?;
        app.wait_for("id:ok-profile")?;
        app.wait_for("text:/open=true pending=Run/")?;
        app.clear("id:configuration-name")?;
        app.press("id:ok-profile")?;
        app.wait_for("Enter a unique, non-empty configuration name.")?;
        app.wait_for("id:ok-profile")?;
        assert_eq!(backend.builds.load(std::sync::atomic::Ordering::Relaxed), 0);
        app.type_text("id:configuration-name", "confirmed-entry")?;
        app.press("id:ok-profile")?;
        app.wait_for_gone("id:ok-profile", gone)?;
        wait_counter(&backend.builds, 1, "build")?;
        wait_counter(&backend.syncs, 1, "sync")?;
        wait_counter(&backend.installs, 1, "install")?;
        wait_counter(&backend.launches, 1, "launch")?;
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(backend.builds.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(backend.syncs.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(
            backend.installs.load(std::sync::atomic::Ordering::Relaxed),
            1
        );
        assert_eq!(
            backend.launches.load(std::sync::atomic::Ordering::Relaxed),
            1
        );
        assert_eq!(backend.build_requests.lock().unwrap().len(), 1);
        assert_eq!(
            backend.launch_configs.lock().unwrap()[0].launch_args,
            vec!["--entry"]
        );
        {
            let recorded = saved.lock().unwrap();
            let last = recorded.last().expect("confirmed profiles");
            assert_eq!(last.items[0].name, "confirmed-entry");
            assert!(last.items[0].show_before_launch);
            assert!(last.items[0].sync_before_build);
        }
        app.wait_for("text:/active=confirmed-entry/")?;
        app.wait_for("text:/open=false pending=none/")?;
        app.wait_for("text:/busy=false/")?;

        // Another row launches its own confirmation page and parameters.
        app.press("id:confirm-run-second")?;
        app.wait_for("id:ok-profile")?;
        app.wait_for("text:/open=true pending=Run/")?;
        assert_eq!(
            app.screen().input_text("id:configuration-name")?,
            Some("second")
        );
        app.press("id:ok-profile")?;
        app.wait_for_gone("id:ok-profile", gone)?;
        wait_counter(&backend.launches, 2, "second launch")?;
        wait_counter(&backend.builds, 2, "second build")?;
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(
            backend.launches.load(std::sync::atomic::Ordering::Relaxed),
            2
        );
        assert_eq!(backend.builds.load(std::sync::atomic::Ordering::Relaxed), 2);
        assert_eq!(backend.build_requests.lock().unwrap().len(), 2);
        assert_eq!(
            backend.launch_configs.lock().unwrap()[1].launch_args,
            vec!["--second"]
        );
        app.wait_for("text:/active=second/")?;
        Ok(())
    }

    #[test]
    fn confirmation_preserves_debug_intent_and_runs_before_launch_once() -> Result<(), String> {
        let (_restore, backend, _saved) = install_confirmation_services();
        let mut app = start_confirmation_harness();
        let gone = Duration::from_secs(2);

        app.wait_for("id:confirm-debug")?;
        app.press("id:confirm-debug")?;
        app.wait_for("id:ok-profile")?;
        app.wait_for("text:/open=true pending=Debug/")?;
        assert_eq!(backend.builds.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert_eq!(
            backend.launches.load(std::sync::atomic::Ordering::Relaxed),
            0
        );
        assert_eq!(
            backend.sessions.load(std::sync::atomic::Ordering::Relaxed),
            0
        );
        app.press("id:ok-profile")?;
        app.wait_for_gone("id:ok-profile", gone)?;
        wait_counter(&backend.sessions, 1, "debug session")?;
        wait_counter(&backend.launches, 1, "debug launch")?;
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(
            backend.sessions.load(std::sync::atomic::Ordering::Relaxed),
            1
        );
        assert_eq!(
            backend.launches.load(std::sync::atomic::Ordering::Relaxed),
            1
        );
        assert_eq!(backend.builds.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert!(backend.launch_configs.lock().unwrap()[0].debug_mode);
        app.wait_for("text:/open=false pending=none/")?;
        Ok(())
    }

    #[component]
    fn LegacyBeforeLaunchFlagHarness() -> impl IntoElement {
        untracked(|| {
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            crate::plugins::initialize();
            crate::store::seed_plugin_editor();
            profiles::seed_profiles_for_test(
                confirmation_project(),
                open_deveco_core::RunConfigurations {
                    items: vec![open_deveco_core::RunConfiguration {
                        name: "entry".into(),
                        module_name: "entry".into(),
                        product_name: "default".into(),
                        target_name: "default".into(),
                        ability_name: "EntryAbility".into(),
                        ..Default::default()
                    }],
                    active: 0,
                },
            );
            profiles::seed_devices_for_test(
                vec![open_deveco_core::DeviceInfo {
                    id: "phone".into(),
                    name: "phone".into(),
                    state: open_deveco_core::DeviceState::Online,
                    is_emulator: false,
                }],
                "phone",
            );
        });
        let _timer = set_interval(Duration::from_millis(20), store::poll_runtime_streams);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(primary_button("Open config", profiles::open).test_id("legacy-open"))
                    .child(primary_button("Run", store::trigger_run).test_id("legacy-run")),
            )
            .child(
                text(|| {
                    let draft = profiles::draft();
                    format!(
                        "open={} steps={} sync={} clean={} busy={}",
                        profiles::is_open(),
                        draft.config.before_launch.len(),
                        draft.config.sync_before_build,
                        draft.config.clean_before_build,
                        store::build_busy()
                    )
                })
                .test_id("legacy-status"),
            )
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(when(profiles::is_open, content)),
            )
    }

    #[test]
    fn removing_added_sync_and_clean_steps_clears_legacy_flags_after_save_and_reopen()
    -> Result<(), String> {
        let (_restore, backend, saved) = install_confirmation_services();
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<LegacyBeforeLaunchFlagHarness>());
        config.viewport = Size::new(px(1000.), px(1700.));
        let mut app = Headless::start(config).unwrap();
        let gone = Duration::from_secs(2);

        app.wait_for("id:legacy-open")?;
        app.press("id:legacy-open")?;
        app.wait_for("id:before-launch-add")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:run_config.clean_first")?
                .checked,
            Some(nsh_core::Checked::False)
        );

        app.press("id:before-launch-add")?;
        app.wait_for("id:before-launch-add-clean")?;
        app.press("id:before-launch-add-clean")?;
        app.wait_for("text:/steps=1 sync=false clean=true/")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:run_config.clean_first")?
                .checked,
            Some(nsh_core::Checked::True)
        );
        app.press("id:run_config.remove_step.0")?;
        app.wait_for("text:/steps=0 sync=false clean=false/")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:run_config.clean_first")?
                .checked,
            Some(nsh_core::Checked::False)
        );

        app.press("id:before-launch-add")?;
        app.wait_for("id:before-launch-add-sync")?;
        app.press("id:before-launch-add-sync")?;
        app.wait_for("text:/steps=1 sync=true clean=false/")?;
        app.press("id:before-launch-add")?;
        app.wait_for("id:before-launch-add-sync")?;
        app.press("id:before-launch-add-sync")?;
        app.wait_for("text:/steps=2 sync=true clean=false/")?;
        app.press("id:run_config.remove_step.1")?;
        app.wait_for("text:/steps=1 sync=true clean=false/")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:run_config.sync_first")?
                .checked,
            Some(nsh_core::Checked::True)
        );
        app.press("id:run_config.remove_step.0")?;
        app.wait_for("text:/steps=0 sync=false clean=false/")?;

        app.press("id:ok-profile")?;
        app.wait_for_gone("id:ok-profile", gone)?;
        // The configuration returns to its original saved state, so no new
        // persistence write is required; if one happened it must stay clean.
        if let Some(profiles) = saved.lock().unwrap().last() {
            let config = &profiles.items[0];
            assert!(!config.sync_before_build);
            assert!(!config.clean_before_build);
            assert!(config.before_launch.is_empty());
        }

        app.press("id:legacy-open")?;
        app.wait_for("id:before-launch-add")?;
        app.wait_for("text:/open=true steps=0 sync=false clean=false/")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:run_config.sync_first")?
                .checked,
            Some(nsh_core::Checked::False)
        );
        assert_eq!(
            app.screen()
                .accessibility_state("id:run_config.clean_first")?
                .checked,
            Some(nsh_core::Checked::False)
        );
        app.press("id:cancel-profile")?;
        app.wait_for_gone("id:ok-profile", gone)?;

        app.press("id:legacy-run")?;
        wait_counter(&backend.launches, 1, "launch")?;
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(backend.builds.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(backend.syncs.load(std::sync::atomic::Ordering::Relaxed), 0);
        let requests = backend.build_requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].task, open_deveco_core::BuildTask::Build);
        Ok(())
    }

    fn external_tool_test_root() -> std::path::PathBuf {
        std::env::temp_dir().join("open-deveco-test-before-launch-tools")
    }

    fn external_tool_fixture(name: &str) -> open_deveco_core::model::developer_tools::ExternalTool {
        let root = external_tool_test_root();
        open_deveco_core::model::developer_tools::ExternalTool {
            workspace: root,
            name: name.into(),
            group: "Project".into(),
            description: format!("{name} description"),
            program: std::env::current_exe()
                .expect("current executable")
                .to_string_lossy()
                .into_owned(),
            ..Default::default()
        }
    }

    fn external_tool_status() -> String {
        let draft = profiles::draft();
        let first = match draft.config.before_launch.first() {
            Some(open_deveco_core::BeforeLaunchStep::ExternalTool { command }) => {
                format!("external:{command}")
            }
            Some(open_deveco_core::BeforeLaunchStep::Build) => "build".into(),
            Some(_) => "other".into(),
            None => "none".into(),
        };
        let picker = profiles::external_tool_picker().map_or_else(
            || "closed".to_owned(),
            |picker| {
                format!(
                    "editing={} selected={}",
                    picker
                        .editing
                        .map_or_else(|| "new".into(), |index| index.to_string()),
                    picker.selected
                )
            },
        );
        format!(
            "steps={} first={first} picker={picker}",
            draft.config.before_launch.len()
        )
    }

    fn external_tool_harness_body() -> impl IntoElement {
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(
                        primary_button("OpenConfig", profiles::open).test_id("open-config-tools"),
                    )
                    .child(
                        secondary_button("ClearTools", || {
                            store::seed_external_tools_for_test(Vec::new())
                        })
                        .test_id("clear-external-tools"),
                    ),
            )
            .child(text(external_tool_status).test_id("external-tool-status"))
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(when(profiles::is_open, content)),
            )
    }

    #[component]
    fn ExternalToolPickerHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        untracked(|| {
            let root = external_tool_test_root();
            store::seed_external_tools_for_test(vec![
                external_tool_fixture("Inspect"),
                external_tool_fixture("Lint"),
            ]);
            profiles::seed_profiles_for_test(
                open_deveco_core::ProjectInfo {
                    arkui_x: None,
                    name: "Demo".into(),
                    root,
                    bundle_name: Some("com.example.demo".into()),
                    modules: vec![],
                    products: vec![open_deveco_core::ProductInfo {
                        name: "default".into(),
                        ..Default::default()
                    }],
                    build_modes: vec!["debug".into(), "release".into()],
                },
                open_deveco_core::RunConfigurations {
                    items: vec![open_deveco_core::RunConfiguration {
                        name: "entry".into(),
                        ..Default::default()
                    }],
                    active: 0,
                },
            );
        });
        external_tool_harness_body()
    }

    #[component]
    fn DeletedExternalToolHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        untracked(|| {
            let root = external_tool_test_root();
            store::seed_external_tools_for_test(vec![external_tool_fixture("Inspect")]);
            profiles::seed_profiles_for_test(
                open_deveco_core::ProjectInfo {
                    arkui_x: None,
                    name: "Demo".into(),
                    root,
                    bundle_name: Some("com.example.demo".into()),
                    modules: vec![],
                    products: vec![open_deveco_core::ProductInfo {
                        name: "default".into(),
                        ..Default::default()
                    }],
                    build_modes: vec!["debug".into(), "release".into()],
                },
                open_deveco_core::RunConfigurations {
                    items: vec![open_deveco_core::RunConfiguration {
                        name: "entry".into(),
                        before_launch: vec![open_deveco_core::BeforeLaunchStep::ExternalTool {
                            command: "ide.external:Ghost".into(),
                        }],
                        ..Default::default()
                    }],
                    active: 0,
                },
            );
            profiles::open();
        });
        external_tool_harness_body()
    }

    #[test]
    fn before_launch_external_tool_picker_cancels_confirms_edits_and_persists_by_id()
    -> Result<(), String> {
        let (_guard, saved) = install_memory_project();
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<ExternalToolPickerHarness>());
        config.viewport = Size::new(px(1000.), px(1700.));
        let mut app = Headless::start(config).unwrap();
        let gone = Duration::from_secs(1);

        app.wait_for("id:open-config-tools")?;
        app.press("id:open-config-tools")?;
        app.wait_for("id:before-launch-add")?;
        app.wait_for("text:/steps=0 first=none picker=closed/")?;

        // Opening External Tool shows the configured tool chooser without
        // inserting a placeholder step, and cancel discards the selection.
        app.press("id:before-launch-add")?;
        app.wait_for("id:before-launch-add-external")?;
        app.press("id:before-launch-add-external")?;
        app.wait_for("id:external-tool-picker")?;
        app.wait_for("text:/picker=editing=new selected=/")?;
        assert!(!app.screen().enabled("id:external-tool-picker-ok")?);
        app.press("id:external-tool-choice.0")?;
        app.wait_for("text:/picker=editing=new selected=ide.external:Inspect/")?;
        assert!(app.screen().enabled("id:external-tool-picker-ok")?);
        app.press("id:external-tool-picker-cancel")?;
        app.wait_for_gone("id:external-tool-picker", gone)?;
        app.wait_for("text:/steps=0 first=none picker=closed/")?;

        // Confirming a tool stores its registry ID and shows its title.
        app.press("id:before-launch-add")?;
        app.wait_for("id:before-launch-add-external")?;
        app.press("id:before-launch-add-external")?;
        app.wait_for("id:external-tool-picker")?;
        app.press("id:external-tool-choice.0")?;
        app.wait_for("text:/picker=editing=new selected=ide.external:Inspect/")?;
        app.press("id:external-tool-picker-ok")?;
        app.wait_for_gone("id:external-tool-picker", gone)?;
        app.wait_for("text:/steps=1 first=external:ide.external:Inspect picker=closed/")?;
        app.wait_for("text:/External Tool: Inspect/")?;

        // The row can be re-edited; cancelling a replacement keeps the old tool.
        app.press("id:run_config.edit_step.0")?;
        app.wait_for("id:external-tool-picker")?;
        app.wait_for("text:/picker=editing=0 selected=ide.external:Inspect/")?;
        assert!(app.screen().selected("id:external-tool-choice.0")?);
        app.press("id:external-tool-choice.1")?;
        app.wait_for("text:/picker=editing=0 selected=ide.external:Lint/")?;
        app.press("id:external-tool-picker-cancel")?;
        app.wait_for_gone("id:external-tool-picker", gone)?;
        app.wait_for("text:/steps=1 first=external:ide.external:Inspect picker=closed/")?;
        app.wait_for("text:/External Tool: Inspect/")?;

        app.press("id:run_config.edit_step.0")?;
        app.wait_for("id:external-tool-picker")?;
        app.press("id:external-tool-choice.1")?;
        app.wait_for("text:/picker=editing=0 selected=ide.external:Lint/")?;
        app.press("id:external-tool-picker-ok")?;
        app.wait_for_gone("id:external-tool-picker", gone)?;
        app.wait_for("text:/steps=1 first=external:ide.external:Lint picker=closed/")?;
        app.wait_for("text:/External Tool: Lint/")?;

        // Confirm persists the ID; reopening resolves the same tool by ID.
        app.press("id:ok-profile")?;
        app.wait_for_gone("id:before-launch-add", gone)?;
        {
            let recorded = saved.lock().unwrap();
            let last = recorded.last().expect("persisted configuration");
            assert_eq!(
                last.items[0].before_launch,
                vec![open_deveco_core::BeforeLaunchStep::ExternalTool {
                    command: "ide.external:Lint".into(),
                }]
            );
        }
        app.press("id:open-config-tools")?;
        app.wait_for("id:before-launch-add")?;
        app.wait_for("text:/steps=1 first=external:ide.external:Lint/")?;
        app.wait_for("text:/External Tool: Lint/")?;
        Ok(())
    }

    #[test]
    fn before_launch_external_tool_picker_explains_deleted_tool_and_offers_replacement()
    -> Result<(), String> {
        let (_guard, _saved) = install_memory_project();
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<DeletedExternalToolHarness>());
        config.viewport = Size::new(px(1000.), px(1700.));
        let mut app = Headless::start(config).unwrap();
        let gone = Duration::from_secs(1);

        app.wait_for("id:before-launch-add")?;
        app.wait_for("text:/External Tool: Ghost \\(tool deleted\\)/")?;
        app.press("id:run_config.edit_step.0")?;
        app.wait_for("id:external-tool-picker")?;
        app.wait_for("id:external-tool-picker-deleted")?;
        assert!(!app.screen().enabled("id:external-tool-picker-ok")?);

        // Selecting another configured tool recovers the step and persists its ID.
        app.press("id:external-tool-choice.0")?;
        app.wait_for("text:/picker=editing=0 selected=ide.external:Inspect/")?;
        assert!(app.screen().enabled("id:external-tool-picker-ok")?);
        app.press("id:external-tool-picker-ok")?;
        app.wait_for_gone("id:external-tool-picker", gone)?;
        app.wait_for("text:/steps=1 first=external:ide.external:Inspect picker=closed/")?;
        app.wait_for("text:/External Tool: Inspect/")?;
        Ok(())
    }

    fn configuration_target_test_project() -> open_deveco_core::ProjectInfo {
        open_deveco_core::ProjectInfo {
            arkui_x: None,
            name: "Demo".into(),
            root: std::env::temp_dir().join("open-deveco-test-before-launch-targets"),
            bundle_name: Some("com.example.demo".into()),
            modules: vec![],
            products: vec![open_deveco_core::ProductInfo {
                name: "default".into(),
                ..Default::default()
            }],
            build_modes: vec!["debug".into(), "release".into()],
        }
    }

    fn configuration_target_status() -> String {
        let draft = profiles::draft();
        let first = match draft.config.before_launch.first() {
            Some(open_deveco_core::BeforeLaunchStep::RunConfiguration { name }) => {
                format!("config:{name}")
            }
            Some(_) => "other".into(),
            None => "none".into(),
        };
        let picker = profiles::configuration_picker().map_or_else(
            || "closed".to_owned(),
            |picker| {
                format!(
                    "editing={} selected={}",
                    picker
                        .editing
                        .map_or_else(|| "new".into(), |index| index.to_string()),
                    picker.selected
                )
            },
        );
        let candidates = profiles::configuration_targets()
            .into_iter()
            .map(|target| target.name)
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "steps={} first={first} picker={picker} candidates={candidates}",
            draft.config.before_launch.len()
        )
    }

    fn configuration_target_harness_body() -> impl IntoElement {
        view()
            .size_full()
            .flex_col()
            .child(primary_button("OpenConfig", profiles::open).test_id("open-config-targets"))
            .child(text(configuration_target_status).test_id("configuration-target-status"))
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(when(profiles::is_open, content)),
            )
    }

    fn target_configuration(
        name: &str,
        kind: open_deveco_core::RunConfigurationKind,
    ) -> open_deveco_core::RunConfiguration {
        open_deveco_core::RunConfiguration {
            name: name.into(),
            kind,
            ..Default::default()
        }
    }

    #[component]
    fn ConfigurationTargetHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        untracked(|| {
            profiles::seed_profiles_for_test(
                configuration_target_test_project(),
                open_deveco_core::RunConfigurations {
                    items: vec![
                        target_configuration("entry", open_deveco_core::RunConfigurationKind::App),
                        target_configuration(
                            "Hvigor Task",
                            open_deveco_core::RunConfigurationKind::HvigorTask,
                        ),
                        target_configuration("Attach", open_deveco_core::RunConfigurationKind::App),
                    ],
                    active: 2,
                },
            );
        });
        configuration_target_harness_body()
    }

    #[component]
    fn DeletedConfigurationTargetHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        untracked(|| {
            let mut attach =
                target_configuration("Attach", open_deveco_core::RunConfigurationKind::App);
            attach
                .before_launch
                .push(open_deveco_core::BeforeLaunchStep::RunConfiguration {
                    name: "Ghost".into(),
                });
            profiles::seed_profiles_for_test(
                configuration_target_test_project(),
                open_deveco_core::RunConfigurations {
                    items: vec![
                        target_configuration("entry", open_deveco_core::RunConfigurationKind::App),
                        attach,
                    ],
                    active: 1,
                },
            );
            profiles::open();
        });
        configuration_target_harness_body()
    }

    #[component]
    fn RenamedConfigurationTargetHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        untracked(|| {
            let mut attach =
                target_configuration("Attach", open_deveco_core::RunConfigurationKind::App);
            attach
                .before_launch
                .push(open_deveco_core::BeforeLaunchStep::RunConfiguration {
                    name: "Target".into(),
                });
            profiles::seed_profiles_for_test(
                configuration_target_test_project(),
                open_deveco_core::RunConfigurations {
                    items: vec![
                        target_configuration("entry", open_deveco_core::RunConfigurationKind::App),
                        target_configuration("Target", open_deveco_core::RunConfigurationKind::App),
                        attach,
                    ],
                    active: 2,
                },
            );
            profiles::open();
        });
        configuration_target_harness_body()
    }

    #[test]
    fn before_launch_configuration_picker_requires_choice_cancels_edits_and_persists()
    -> Result<(), String> {
        let (_guard, saved) = install_memory_project();
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<ConfigurationTargetHarness>());
        config.viewport = Size::new(px(1000.), px(1700.));
        let mut app = Headless::start(config).unwrap();
        let gone = Duration::from_secs(1);

        app.wait_for("id:open-config-targets")?;
        app.press("id:open-config-targets")?;
        app.wait_for("id:before-launch-add")?;
        app.wait_for("text:/steps=0 first=none picker=closed candidates=entry,Hvigor Task/")?;

        // Adding opens an explicit picker listing every other configuration;
        // nothing is inserted until a target is confirmed.
        app.press("id:before-launch-add")?;
        app.wait_for("id:before-launch-add-config")?;
        app.press("id:before-launch-add-config")?;
        app.wait_for("id:configuration-picker")?;
        app.wait_for("text:/picker=editing=new selected= candidates=entry,Hvigor Task/")?;
        assert!(!app.screen().enabled("id:configuration-picker-ok")?);
        assert!(app.screen().layout("id:configuration-choice.0")?.is_some());
        assert!(app.screen().layout("id:configuration-choice.1")?.is_some());
        app.press("id:configuration-choice.1")?;
        app.wait_for("text:/picker=editing=new selected=Hvigor Task /")?;
        assert!(app.screen().enabled("id:configuration-picker-ok")?);
        app.press("id:configuration-picker-cancel")?;
        app.wait_for_gone("id:configuration-picker", gone)?;
        app.wait_for("text:/steps=0 first=none picker=closed/")?;

        // Confirming inserts the selected target.
        app.press("id:before-launch-add")?;
        app.wait_for("id:before-launch-add-config")?;
        app.press("id:before-launch-add-config")?;
        app.wait_for("id:configuration-picker")?;
        app.press("id:configuration-choice.0")?;
        app.wait_for("text:/picker=editing=new selected=entry /")?;
        app.press("id:configuration-picker-ok")?;
        app.wait_for_gone("id:configuration-picker", gone)?;
        app.wait_for("text:/steps=1 first=config:entry picker=closed/")?;
        app.wait_for("text:/Run Another Configuration: entry/")?;

        // Editing an existing step selects its target and cancels without changes.
        app.press("id:run_config.edit_step.0")?;
        app.wait_for("id:configuration-picker")?;
        app.wait_for("text:/picker=editing=0 selected=entry /")?;
        assert!(app.screen().selected("id:configuration-choice.0")?);
        app.press("id:configuration-choice.1")?;
        app.wait_for("text:/picker=editing=0 selected=Hvigor Task /")?;
        app.press("id:configuration-picker-cancel")?;
        app.wait_for_gone("id:configuration-picker", gone)?;
        app.wait_for("text:/steps=1 first=config:entry picker=closed/")?;
        app.wait_for("text:/Run Another Configuration: entry/")?;

        // Confirming the replacement updates the step.
        app.press("id:run_config.edit_step.0")?;
        app.wait_for("id:configuration-picker")?;
        app.press("id:configuration-choice.1")?;
        app.wait_for("text:/picker=editing=0 selected=Hvigor Task /")?;
        app.press("id:configuration-picker-ok")?;
        app.wait_for_gone("id:configuration-picker", gone)?;
        app.wait_for("text:/steps=1 first=config:Hvigor Task picker=closed/")?;
        app.wait_for("text:/Run Another Configuration: Hvigor Task/")?;

        // The chosen target persists and reopens with the same name selected.
        app.press("id:ok-profile")?;
        app.wait_for_gone("id:before-launch-add", gone)?;
        {
            let recorded = saved.lock().unwrap();
            let last = recorded.last().expect("persisted configuration");
            assert_eq!(
                last.items[2].before_launch,
                vec![open_deveco_core::BeforeLaunchStep::RunConfiguration {
                    name: "Hvigor Task".into(),
                }]
            );
        }
        app.press("id:open-config-targets")?;
        app.wait_for("text:/steps=1 first=config:Hvigor Task picker=closed/")?;
        app.wait_for("text:/Run Another Configuration: Hvigor Task/")?;
        app.press("id:run_config.edit_step.0")?;
        app.wait_for("id:configuration-picker")?;
        app.wait_for("text:/picker=editing=0 selected=Hvigor Task /")?;
        assert!(app.screen().selected("id:configuration-choice.1")?);
        app.press("id:configuration-picker-cancel")?;
        Ok(())
    }

    #[test]
    fn before_launch_configuration_picker_reports_deleted_target_and_allows_replacement()
    -> Result<(), String> {
        let (_guard, saved) = install_memory_project();
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<
            DeletedConfigurationTargetHarness,
        >());
        config.viewport = Size::new(px(1000.), px(1700.));
        let mut app = Headless::start(config).unwrap();
        let gone = Duration::from_secs(1);

        app.wait_for("id:before-launch-add")?;
        app.wait_for(
            "text:/Run Another Configuration: Ghost \\(configuration deleted or renamed\\)/",
        )?;
        app.wait_for("text:/steps=1 first=config:Ghost picker=closed candidates=entry/")?;
        app.press("id:run_config.edit_step.0")?;
        app.wait_for("id:configuration-picker")?;
        app.wait_for("id:configuration-picker-missing")?;
        app.wait_for("text:/picker=editing=0 selected= candidates=entry/")?;
        assert!(!app.screen().enabled("id:configuration-picker-ok")?);

        app.press("id:configuration-choice.0")?;
        app.wait_for_gone("id:configuration-picker-missing", gone)?;
        app.wait_for("text:/picker=editing=0 selected=entry /")?;
        assert!(app.screen().enabled("id:configuration-picker-ok")?);
        app.press("id:configuration-picker-ok")?;
        app.wait_for_gone("id:configuration-picker", gone)?;
        app.wait_for("text:/steps=1 first=config:entry picker=closed/")?;
        app.wait_for("text:/Run Another Configuration: entry/")?;

        app.press("id:ok-profile")?;
        app.wait_for_gone("id:before-launch-add", gone)?;
        let recorded = saved.lock().unwrap();
        let last = recorded.last().expect("persisted configuration");
        assert_eq!(
            last.items[1].before_launch,
            vec![open_deveco_core::BeforeLaunchStep::RunConfiguration {
                name: "entry".into(),
            }]
        );
        Ok(())
    }

    #[test]
    fn before_launch_configuration_picker_reports_renamed_target_and_allows_reselection()
    -> Result<(), String> {
        let (_guard, saved) = install_memory_project();
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<
            RenamedConfigurationTargetHarness,
        >());
        config.viewport = Size::new(px(1000.), px(1700.));
        let mut app = Headless::start(config).unwrap();
        let gone = Duration::from_secs(1);

        app.wait_for("id:configuration-name")?;
        app.wait_for("text:/steps=1 first=config:Target picker=closed candidates=entry,Target/")?;
        app.press("text:/^Target$/ >> nth=0")?;
        app.wait_until(
            "Target configuration selected",
            std::time::Duration::from_secs(2),
            |screen| screen.input_text("id:configuration-name").ok().flatten() == Some("Target"),
        )?;
        app.clear("id:configuration-name")?;
        app.type_text("id:configuration-name", "Renamed Target")?;
        app.press("Attach")?;
        app.wait_for(
            "text:/steps=1 first=config:Target picker=closed candidates=entry,Renamed Target/",
        )?;
        app.wait_for(
            "text:/Run Another Configuration: Target \\(configuration deleted or renamed\\)/",
        )?;

        app.press("id:run_config.edit_step.0")?;
        app.wait_for("id:configuration-picker")?;
        app.wait_for("id:configuration-picker-missing")?;
        app.press("id:configuration-choice.1")?;
        app.wait_for("text:/picker=editing=0 selected=Renamed Target /")?;
        app.press("id:configuration-picker-ok")?;
        app.wait_for_gone("id:configuration-picker", gone)?;
        app.wait_for("text:/steps=1 first=config:Renamed Target picker=closed/")?;
        app.wait_for("text:/Run Another Configuration: Renamed Target/")?;

        app.press("id:ok-profile")?;
        app.wait_for_gone("id:before-launch-add", gone)?;
        let recorded = saved.lock().unwrap();
        let last = recorded.last().expect("persisted configuration");
        assert_eq!(last.items[1].name, "Renamed Target");
        assert_eq!(
            last.items[2].before_launch,
            vec![open_deveco_core::BeforeLaunchStep::RunConfiguration {
                name: "Renamed Target".into(),
            }]
        );
        Ok(())
    }
    fn hvigor_picker_project() -> open_deveco_core::ProjectInfo {
        let module = |name: &str| open_deveco_core::ModuleInfo {
            name: name.into(),
            kind: open_deveco_core::ModuleKind::Entry,
            root: format!("demo/{name}").into(),
            targets: vec![open_deveco_core::ModuleTargetInfo {
                name: "default".into(),
                apply_to_products: vec!["default".into()],
            }],
            abilities: Vec::new(),
            device_types: Vec::new(),
        };
        open_deveco_core::ProjectInfo {
            arkui_x: None,
            name: "Demo".into(),
            root: "demo".into(),
            bundle_name: Some("com.example.demo".into()),
            modules: vec![module("entry"), module("feature")],
            products: vec![open_deveco_core::ProductInfo {
                name: "default".into(),
                ..Default::default()
            }],
            build_modes: vec!["debug".into(), "release".into()],
        }
    }

    fn hvigor_picker_status() -> String {
        let draft = profiles::draft();
        let steps = if draft.config.before_launch.is_empty() {
            "none".to_owned()
        } else {
            draft
                .config
                .before_launch
                .iter()
                .map(|step| match step {
                    open_deveco_core::BeforeLaunchStep::HvigorTask { name, module } => {
                        format!("hvigor:{}:{name}", module.as_deref().unwrap_or("project"))
                    }
                    open_deveco_core::BeforeLaunchStep::Build => "build".into(),
                    _ => "other".into(),
                })
                .collect::<Vec<_>>()
                .join(",")
        };
        let picker = profiles::hvigor_task_picker().map_or_else(
            || "closed".to_owned(),
            |picker| {
                let editing = picker
                    .editing
                    .map_or_else(|| "new".to_owned(), |index| index.to_string());
                let selected = if picker.name.is_empty() {
                    "none".to_owned()
                } else {
                    format!(
                        "{}:{}",
                        picker.module.as_deref().unwrap_or("project"),
                        picker.name
                    )
                };
                format!("editing={editing} selected={selected}")
            },
        );
        format!("steps={steps} picker={picker}")
    }

    #[component]
    fn HvigorTaskPickerHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        untracked(|| {
            profiles::seed_profiles_for_test(
                hvigor_picker_project(),
                open_deveco_core::RunConfigurations {
                    items: vec![open_deveco_core::RunConfiguration {
                        name: "entry".into(),
                        module_name: "entry".into(),
                        product_name: "default".into(),
                        target_name: "default".into(),
                        ..Default::default()
                    }],
                    active: 0,
                },
            );
        });
        view()
            .size_full()
            .flex_col()
            .child(primary_button("OpenConfig", profiles::open).test_id("open-config-hvigor"))
            .child(text(hvigor_picker_status).test_id("hvigor-step-status"))
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(when(profiles::is_open, content)),
            )
    }

    #[test]
    fn before_launch_hvigor_task_picker_selects_module_tasks_edits_cancels_and_persists()
    -> Result<(), String> {
        let (_guard, saved) = install_memory_project();
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<HvigorTaskPickerHarness>());
        config.viewport = Size::new(px(1000.), px(1700.));
        let mut app = Headless::start(config).unwrap();
        let gone = Duration::from_secs(1);

        app.wait_for("id:open-config-hvigor")?;
        app.press("id:open-config-hvigor")?;
        app.wait_for("id:before-launch-add")?;
        app.wait_for("text:/steps=none picker=closed/")?;

        // Opening Hvigor Task shows project and per-module choices without
        // inserting a placeholder, and cancelling leaves the pipeline intact.
        app.press("id:before-launch-add")?;
        app.wait_for("id:before-launch-add-hvigor")?;
        app.press("id:before-launch-add-hvigor")?;
        app.wait_for("id:hvigor-task-picker")?;
        app.wait_for("text:/picker=editing=new selected=none/")?;
        assert!(!app.screen().enabled("id:hvigor-task-picker-ok")?);
        app.wait_for("id:hvigor-task-choice:@project:assembleApp")?;
        app.wait_for("id:hvigor-task-choice:entry:assembleHap")?;
        app.wait_for("id:hvigor-task-choice:feature:assembleHap")?;
        app.press("id:hvigor-task-choice:feature:assembleHap")?;
        app.wait_for("text:/picker=editing=new selected=feature:assembleHap/")?;
        assert!(
            app.screen()
                .selected("id:hvigor-task-choice:feature:assembleHap")?
        );
        assert!(app.screen().enabled("id:hvigor-task-picker-ok")?);
        app.press("id:hvigor-task-picker-cancel")?;
        app.wait_for_gone("id:hvigor-task-picker", gone)?;
        app.wait_for("text:/steps=none picker=closed/")?;

        // Confirm a module-level task and show its module in the step row.
        app.press("id:before-launch-add")?;
        app.wait_for("id:before-launch-add-hvigor")?;
        app.press("id:before-launch-add-hvigor")?;
        app.wait_for("id:hvigor-task-picker")?;
        app.press("id:hvigor-task-choice:feature:assembleHap")?;
        app.wait_for("text:/picker=editing=new selected=feature:assembleHap/")?;
        app.press("id:hvigor-task-picker-ok")?;
        app.wait_for_gone("id:hvigor-task-picker", gone)?;
        app.wait_for("text:/steps=hvigor:feature:assembleHap picker=closed/")?;
        app.wait_for("text:/Hvigor: feature:assembleHap/")?;

        // Adding a project-level task preserves the existing module step.
        app.press("id:before-launch-add")?;
        app.wait_for("id:before-launch-add-hvigor")?;
        app.press("id:before-launch-add-hvigor")?;
        app.wait_for("id:hvigor-task-picker")?;
        app.press("id:hvigor-task-choice:@project:assembleApp")?;
        app.wait_for("text:/picker=editing=new selected=project:assembleApp/")?;
        app.press("id:hvigor-task-picker-ok")?;
        app.wait_for_gone("id:hvigor-task-picker", gone)?;
        app.wait_for(
            "text:/steps=hvigor:feature:assembleHap,hvigor:project:assembleApp picker=closed/",
        )?;
        app.wait_for("text:/Hvigor: assembleApp/")?;

        // Re-editing preselects the saved module/task; cancel keeps it and
        // confirming another module replaces only that step.
        app.press("id:run_config.edit_step.0")?;
        app.wait_for("id:hvigor-task-picker")?;
        app.wait_for("text:/picker=editing=0 selected=feature:assembleHap/")?;
        assert!(
            app.screen()
                .selected("id:hvigor-task-choice:feature:assembleHap")?
        );
        app.press("id:hvigor-task-choice:entry:assembleHap")?;
        app.wait_for("text:/picker=editing=0 selected=entry:assembleHap/")?;
        app.press("id:hvigor-task-picker-cancel")?;
        app.wait_for_gone("id:hvigor-task-picker", gone)?;
        app.wait_for(
            "text:/steps=hvigor:feature:assembleHap,hvigor:project:assembleApp picker=closed/",
        )?;
        app.wait_for("text:/Hvigor: feature:assembleHap/")?;

        app.press("id:run_config.edit_step.0")?;
        app.wait_for("id:hvigor-task-picker")?;
        app.press("id:hvigor-task-choice:entry:assembleHap")?;
        app.wait_for("text:/picker=editing=0 selected=entry:assembleHap/")?;
        app.press("id:hvigor-task-picker-ok")?;
        app.wait_for_gone("id:hvigor-task-picker", gone)?;
        app.wait_for(
            "text:/steps=hvigor:entry:assembleHap,hvigor:project:assembleApp picker=closed/",
        )?;
        app.wait_for("text:/Hvigor: entry:assembleHap/")?;

        // Apply persists both steps; reopening resolves the same module/task.
        app.press("id:ok-profile")?;
        app.wait_for_gone("id:before-launch-add", gone)?;
        {
            let recorded = saved.lock().unwrap();
            let last = recorded.last().expect("persisted configuration");
            assert_eq!(
                last.items[0].before_launch,
                vec![
                    open_deveco_core::BeforeLaunchStep::HvigorTask {
                        name: "assembleHap".into(),
                        module: Some("entry".into()),
                    },
                    open_deveco_core::BeforeLaunchStep::HvigorTask {
                        name: "assembleApp".into(),
                        module: None,
                    },
                ]
            );
        }
        app.press("id:open-config-hvigor")?;
        app.wait_for("id:before-launch-add")?;
        app.wait_for(
            "text:/steps=hvigor:entry:assembleHap,hvigor:project:assembleApp picker=closed/",
        )?;
        app.wait_for("text:/Hvigor: entry:assembleHap/")?;
        app.wait_for("text:/Hvigor: assembleApp/")?;
        app.press("id:run_config.edit_step.0")?;
        app.wait_for("id:hvigor-task-picker")?;
        app.wait_for("text:/picker=editing=0 selected=entry:assembleHap/")?;
        assert!(
            app.screen()
                .selected("id:hvigor-task-choice:entry:assembleHap")?
        );
        app.press("id:hvigor-task-picker-cancel")?;
        app.wait_for_gone("id:hvigor-task-picker", gone)?;
        Ok(())
    }
    #[component]
    fn UnsupportedTargetPickerHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        untracked(|| {
            let root = std::env::temp_dir().join("open-deveco-test-before-launch-targets");
            profiles::seed_profiles_for_test(
                open_deveco_core::ProjectInfo {
                    arkui_x: None,
                    name: "Demo".into(),
                    root,
                    bundle_name: Some("com.example.demo".into()),
                    modules: vec![],
                    products: vec![],
                    build_modes: vec![],
                },
                open_deveco_core::RunConfigurations {
                    items: vec![
                        open_deveco_core::RunConfiguration {
                            name: "entry".into(),
                            ..Default::default()
                        },
                        open_deveco_core::RunConfiguration {
                            name: "Build".into(),
                            kind: open_deveco_core::RunConfigurationKind::HvigorTask,
                            hvigor_task: "assembleApp".into(),
                            ..Default::default()
                        },
                        open_deveco_core::RunConfiguration {
                            name: "Attach".into(),
                            kind: open_deveco_core::RunConfigurationKind::Attach,
                            ..Default::default()
                        },
                    ],
                    active: 0,
                },
            );
        });
        configuration_target_harness_body()
    }

    #[test]
    fn before_launch_configuration_picker_disables_unsupported_and_persists_selection()
    -> Result<(), String> {
        let (_guard, saved) = install_memory_project();
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<UnsupportedTargetPickerHarness>());
        config.viewport = Size::new(px(1000.), px(1700.));
        let mut app = Headless::start(config).unwrap();
        let gone = Duration::from_secs(1);

        app.wait_for("id:open-config-targets")?;
        app.press("id:open-config-targets")?;
        app.wait_for("id:before-launch-add")?;
        app.press("id:before-launch-add")?;
        app.wait_for("id:before-launch-add-config")?;
        app.press("id:before-launch-add-config")?;
        app.wait_for("id:configuration-picker")?;
        app.wait_for("text:/steps=0 first=none picker=editing=new selected=/")?;

        // Supported configurations are selectable; interactive or asynchronous
        // kinds are disabled with an explanation.
        assert!(app.screen().enabled("id:configuration-choice.0")?);
        assert!(!app.screen().enabled("id:configuration-choice.1")?);
        app.wait_for("id:configuration-reason.1")?;
        app.wait_for("text:/cannot run as a Before-Launch step/")?;
        assert!(!app.screen().enabled("id:configuration-picker-ok")?);
        app.press("id:configuration-choice.0")?;
        app.wait_for("text:/picker=editing=new selected=Build/")?;
        assert!(app.screen().enabled("id:configuration-picker-ok")?);

        // Cancelling keeps the draft unchanged.
        app.press("id:configuration-picker-cancel")?;
        app.wait_for_gone("id:configuration-picker", gone)?;
        app.wait_for("text:/steps=0 first=none picker=closed/")?;

        // Confirming inserts the chosen configuration and persists its name.
        app.press("id:before-launch-add")?;
        app.wait_for("id:before-launch-add-config")?;
        app.press("id:before-launch-add-config")?;
        app.wait_for("id:configuration-picker")?;
        app.press("id:configuration-choice.0")?;
        app.press("id:configuration-picker-ok")?;
        app.wait_for_gone("id:configuration-picker", gone)?;
        app.wait_for("text:/steps=1 first=config:Build picker=closed/")?;
        app.wait_for("text:/Run Another Configuration: Build/")?;

        // Existing rows reopen the picker with their current target selected.
        app.press("id:run_config.edit_step.0")?;
        app.wait_for("id:configuration-picker")?;
        app.wait_for("text:/picker=editing=0 selected=Build/")?;
        app.press("id:configuration-picker-cancel")?;
        app.wait_for_gone("id:configuration-picker", gone)?;

        app.press("id:ok-profile")?;
        app.wait_for_gone("id:before-launch-add", gone)?;
        {
            let recorded = saved.lock().unwrap();
            let last = recorded.last().expect("persisted configuration");
            assert_eq!(
                last.items[0].before_launch,
                vec![open_deveco_core::BeforeLaunchStep::RunConfiguration {
                    name: "Build".into(),
                }]
            );
        }
        Ok(())
    }

    fn before_launch_step_label_status() -> String {
        let draft = profiles::draft();
        format!(
            "config={} rows={} steps={}",
            draft.config.name,
            profiles::rows().1.len(),
            draft.config.before_launch.len()
        )
    }

    #[component]
    fn BeforeLaunchStepLabelHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        untracked(|| {
            store::seed_external_tools_for_test(vec![external_tool_fixture("Inspect")]);
            let mut project = configuration_target_test_project();
            project.root = external_tool_test_root();
            profiles::seed_profiles_for_test(
                project,
                open_deveco_core::RunConfigurations {
                    items: vec![
                        open_deveco_core::RunConfiguration {
                            name: "entry".into(),
                            before_launch: vec![
                                open_deveco_core::BeforeLaunchStep::Build,
                                open_deveco_core::BeforeLaunchStep::CleanBuild,
                                open_deveco_core::BeforeLaunchStep::SyncProject,
                                open_deveco_core::BeforeLaunchStep::HvigorTask {
                                    name: "assembleHap".into(),
                                    module: Some("entry".into()),
                                },
                                open_deveco_core::BeforeLaunchStep::ExternalTool {
                                    command: "ide.external:Inspect".into(),
                                },
                                open_deveco_core::BeforeLaunchStep::RunConfiguration {
                                    name: "Other".into(),
                                },
                            ],
                            ..Default::default()
                        },
                        open_deveco_core::RunConfiguration {
                            name: "Other".into(),
                            ..Default::default()
                        },
                    ],
                    active: 0,
                },
            );
            profiles::open();
        });
        view()
            .size_full()
            .flex_col()
            .child(text(before_launch_step_label_status).test_id("before-launch-step-label-status"))
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(
                        secondary_button("en", || crate::i18n::apply_locale(LanguageOption::En))
                            .test_id("locale-en"),
                    )
                    .child(
                        secondary_button("zh-CN", || {
                            crate::i18n::apply_locale(LanguageOption::ZhCn)
                        })
                        .test_id("locale-zh-cn"),
                    )
                    .child(
                        secondary_button("zh-TW", || {
                            crate::i18n::apply_locale(LanguageOption::ZhTw)
                        })
                        .test_id("locale-zh-tw"),
                    )
                    .child(
                        secondary_button("ru", || crate::i18n::apply_locale(LanguageOption::Ru))
                            .test_id("locale-ru"),
                    ),
            )
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(when(profiles::is_open, content)),
            )
    }

    fn assert_before_launch_remove_labels(
        app: &Headless,
        expected: &[&str],
        config_remove: &str,
    ) -> Result<(), String> {
        for (index, label) in expected.iter().enumerate() {
            let selector = format!("id:run_config.remove_step.{index}");
            let button = app
                .screen()
                .accessibility(Some(&selector))?
                .ok_or_else(|| format!("missing step remove button {selector}"))?;
            assert_eq!(
                button.label.as_deref(),
                Some(*label),
                "step {index} remove label"
            );
            assert_eq!(
                app.screen().count(&format!("label:{label}"))?,
                1,
                "step {index} remove label must be unique: {label}"
            );
        }
        let configuration = app
            .screen()
            .accessibility(Some("id:run-config.remove"))?
            .ok_or_else(|| "missing configuration delete button".to_owned())?;
        assert_eq!(configuration.label.as_deref(), Some(config_remove));
        assert_eq!(
            app.screen().count(&format!("label:{config_remove}"))?,
            1,
            "configuration delete label must be unique: {config_remove}"
        );
        assert!(
            expected.iter().all(|label| *label != config_remove),
            "step remove labels must stay distinct from configuration delete"
        );
        Ok(())
    }

    #[test]
    fn before_launch_step_remove_labels_are_distinct_and_localized() -> Result<(), String> {
        let (_guard, _saved) = install_memory_project();
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<BeforeLaunchStepLabelHarness>());
        config.viewport = Size::new(px(1000.), px(1700.));
        let mut app = Headless::start(config).unwrap();
        let gone = Duration::from_secs(1);

        app.wait_for("id:before-launch-step-label-status")?;
        app.wait_for("text:/config=entry rows=2 steps=6/")?;

        const EN: [&str; 6] = [
            "Remove Before-Launch Step: Build",
            "Remove Before-Launch Step: Clean before build",
            "Remove Before-Launch Step: Sync dependencies and check project",
            "Remove Before-Launch Step: Hvigor: entry:assembleHap",
            "Remove Before-Launch Step: External Tool: Inspect",
            "Remove Before-Launch Step: Run Another Configuration: Other",
        ];
        const ZH_CN: [&str; 6] = [
            "移除启动前步骤：构建",
            "移除启动前步骤：构建前清理项目",
            "移除启动前步骤：先同步依赖并检查项目",
            "移除启动前步骤：Hvigor: entry:assembleHap",
            "移除启动前步骤：外部工具: Inspect",
            "移除启动前步骤：运行其他配置: Other",
        ];
        const ZH_TW: [&str; 6] = [
            "移除啟動前步驟：建置",
            "移除啟動前步驟：建置前清理專案",
            "移除啟動前步驟：先同步相依項目並檢查專案",
            "移除啟動前步驟：Hvigor: entry:assembleHap",
            "移除啟動前步驟：外部工具: Inspect",
            "移除啟動前步驟：執行其他設定: Other",
        ];
        const RU: [&str; 6] = [
            "Удалить шаг перед запуском: Сборка",
            "Удалить шаг перед запуском: Очистить перед сборкой",
            "Удалить шаг перед запуском: Синхронизировать зависимости и проверить проект",
            "Удалить шаг перед запуском: Hvigor: entry:assembleHap",
            "Удалить шаг перед запуском: Внешний инструмент: Inspect",
            "Удалить шаг перед запуском: Запуск другой конфигурации: Other",
        ];

        assert_before_launch_remove_labels(&app, &EN, "Remove Configuration")?;
        app.press("id:locale-zh-cn")?;
        app.wait_for("label:移除启动前步骤：构建")?;
        assert_before_launch_remove_labels(&app, &ZH_CN, "移除配置")?;
        app.press("id:locale-zh-tw")?;
        app.wait_for("label:移除啟動前步驟：建置")?;
        assert_before_launch_remove_labels(&app, &ZH_TW, "移除組態")?;
        app.press("id:locale-ru")?;
        app.wait_for("label:Удалить шаг перед запуском: Сборка")?;
        assert_before_launch_remove_labels(&app, &RU, "Удалить конфигурацию")?;
        app.press("id:locale-en")?;
        app.wait_for("label:Remove Before-Launch Step: Build")?;

        // Removing one step keeps the run configuration; configuration deletion
        // remains independently reachable through its own label.
        app.press("label:Remove Before-Launch Step: Clean before build")?;
        app.wait_for("text:/config=entry rows=2 steps=5/")?;
        app.wait_for_gone("label:Remove Before-Launch Step: Clean before build", gone)?;
        let shifted = app
            .screen()
            .accessibility(Some("id:run_config.remove_step.1"))?
            .ok_or_else(|| "missing shifted step remove button".to_owned())?;
        assert_eq!(
            shifted.label.as_deref(),
            Some("Remove Before-Launch Step: Sync dependencies and check project")
        );
        assert_eq!(app.screen().count("label:Remove Configuration")?, 1);

        app.press("label:Remove Configuration")?;
        app.wait_for("text:/config=Other rows=1 steps=0/")?;
        Ok(())
    }
}
