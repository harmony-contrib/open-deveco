//! Inspect an archive, review the exact destination and packages, then
//! require explicit license acceptance before calling the install service.
use super::*;
use crate::controls::{menu_action, modal_backdrop, modal_shell, popup_menu, select_trigger};

pub(super) fn dialog(screen: Screen, dialog: Dialog) -> AnyElement {
    match dialog {
        Dialog::Archive => archive(screen).into_element(),
        Dialog::Review(plan) => review(screen, plan).into_element(),
        Dialog::Remove(version) => remove(screen, version).into_element(),
    }
}

fn heading(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
}

fn footer() -> View {
    view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .gap_2()
        .items_center()
        .justify_end()
}

fn remove(screen: Screen, version: Installed) -> View {
    let close = move || screen.dialog.set(None);
    crate::modals::dismiss_on_escape(close);
    let owner = crate::plugins::app_owner();
    modal_backdrop(
        tr("settings.sdk_uninstall"),
        modal_shell(476.)
            .child(heading("settings.sdk_uninstall"))
            .child(
                text(nsh_core::t!(
                    "settings.sdk_remove_confirm",
                    api = version.api_version.clone()
                ))
                .text_size(px(13.)),
            )
            .child(
                text(version.root.display().to_string())
                    .w_full()
                    .text_size(px(12.)),
            )
            .child(
                footer()
                    .child(secondary_button(tr("modals.cancel"), close))
                    .child(
                        primary_button(tr("settings.sdk_uninstall"), move || {
                            let target = version.clone();
                            close();
                            owner.run(|| store::uninstall_sdk_version(target));
                        })
                        .test_id("sdk-remove-confirm")
                        .disabled(store::sdk_busy),
                    ),
            ),
    )
}

fn component(kind: Kind) -> SharedString {
    if kind == Kind::Bundle {
        tr("settings.sdk_bundle")()
    } else {
        kind.label().into()
    }
}

fn archive(screen: Screen) -> View {
    let path = signal(String::new());
    let api = signal(store::sdk_active_version().unwrap_or_default());
    let kind = signal(Kind::Bundle);
    let error = signal(None::<String>);
    let pending = signal(false);
    let close = move || screen.dialog.set(None);
    crate::modals::dismiss_on_escape(close);
    let disabled = move || {
        pending.get()
            || store::sdk_busy()
            || !store::sdk_root_ready()
            || path.with(|p| p.trim().is_empty())
            || api.with(|s| store::sdk_api(s).is_none())
    };
    let next = move || {
        if disabled() {
            return;
        }
        pending.set(true);
        error.set(None);
        let file = path.get_untracked().trim().to_owned();
        let level = api.get_untracked();
        let kind = kind.get_untracked();
        spawn(async move {
            let result = store::sdk_offline_plan(file.into(), level, kind).await;
            pending.set(false);
            match result {
                Ok(plan) => screen.dialog.set(Some(Dialog::Review(plan))),
                Err(err) => error.set(Some(err)),
            }
        });
    };
    modal_backdrop(
        tr("settings.sdk_offline"),
        modal_shell(540.)
            .child(heading("settings.sdk_offline"))
            .child(text(tr("settings.sdk_archive")).text_size(px(12.)))
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        text_field()
                            .test_id("sdk-archive")
                            .label(tr("settings.sdk_archive"))
                            .flex_1()
                            .min_w(px(0.))
                            .auto_focus(true)
                            .disabled(move || pending.get())
                            .value(move || path.get())
                            .on_change(move |v: &str| {
                                path.set(v.to_owned());
                                error.set(None);
                            }),
                    )
                    .child(
                        icon_button(
                            Lucide::FolderOpen,
                            tr("modals.browse"),
                            || false,
                            move || {
                                open_field_picker(
                                    PathPickerKind::File,
                                    nsh_core::t!("settings.sdk_archive"),
                                    path.get_untracked(),
                                    move |p| {
                                        path.set(p);
                                        error.set(None);
                                    },
                                );
                            },
                        )
                        .disabled(move || pending.get()),
                    ),
            )
            .child(crate::modals::dialogs::form_row(
                "settings.sdk_api",
                text_field()
                    .test_id("sdk-api")
                    .label(tr("settings.sdk_api"))
                    .w(px(142.))
                    .disabled(move || pending.get())
                    .value(move || api.get())
                    .on_change(move |v: &str| {
                        api.set(v.to_owned());
                        error.set(None);
                    })
                    .on_submit(move |_: &str| next()),
            ))
            .child(when(
                move || api.with(|s| !s.is_empty() && store::sdk_api(s).is_none()),
                || {
                    text(tr("settings.sdk_invalid_api"))
                        .text_size(px(12.))
                        .text_color(|| theme().destructive)
                },
            ))
            .child(crate::modals::dialogs::form_row(
                "settings.sdk_component",
                popup_menu()
                    .trigger(
                        select_trigger()
                            .test_id("sdk-component")
                            .disabled(move || pending.get())
                            .w(px(240.))
                            .max_w(relative(1.))
                            .h(px(28.))
                            .child(
                                text(move || component(kind.get()))
                                    .min_w(px(0.))
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(13.)),
                            )
                            .child(lucide_icon(Lucide::ChevronDown, 14., || {
                                color(theme().muted_foreground)
                            })),
                    )
                    .children(
                        std::iter::once(Kind::Bundle)
                            .chain(Kind::ALL)
                            .map(move |value| {
                                menu_action(
                                    move || component(value),
                                    move || {
                                        kind.set(value);
                                        error.set(None);
                                    },
                                )
                                .into_element()
                            }),
                    ),
            ))
            .child(when(
                move || error.with(Option::is_some),
                move || {
                    text(move || error.get().unwrap_or_default())
                        .w_full()
                        .text_size(px(12.))
                        .text_color(|| theme().destructive)
                },
            ))
            .child(when(
                move || pending.get(),
                || text(tr("settings.sdk_stage_verifying")).text_size(px(12.)),
            ))
            .child(
                footer()
                    .child(secondary_button(tr("modals.cancel"), close))
                    .child(
                        primary_button(tr("modals.next"), next)
                            .test_id("sdk-import-next")
                            .disabled(disabled),
                    ),
            ),
    )
}

fn licenses(accepted: Signal<bool>) -> View {
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(
            text(tr("settings.sdk_license_terms"))
                .w_full()
                .text_size(px(13.)),
        )
        .child(
            nsh_base::radio_group()
                .accessibility_label(tr("settings.sdk_licenses"))
                .flex_row()
                .gap_3()
                .children(
                    [
                        (false, "settings.sdk_decline"),
                        (true, "settings.sdk_accept"),
                    ]
                    .map(|(choice, key)| {
                        let checked = move || accepted.get() == choice;
                        nsh_base::radio()
                            .test_id(if choice { "sdk-accept" } else { "sdk-decline" })
                            .checked(checked)
                            .on_change(move |_: &bool| accepted.set(choice))
                            .accessibility_label(tr(key))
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
                            .child(text(tr(key)).text_size(px(13.)))
                            .into_element()
                    }),
                ),
        )
}

fn summary(plan: &store::SdkPlan) -> View {
    let mut body = view().w_full().min_w(px(0.)).flex_col().gap_2();
    body = body
        .child(
            text(tr("settings.sdk_root"))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(text(plan.root.display().to_string()).text_size(px(12.)));
    if let Some(path) = &plan.archive {
        body = body.child(text(path.display().to_string()).text_size(px(12.)));
    }
    let total = plan
        .packages
        .iter()
        .fold(0_u64, |sum, p| sum.saturating_add(p.size_bytes));
    for p in &plan.packages {
        let info = format!(
            "{} · {} · {} · {}",
            p.api_version,
            component(p.component),
            p.version,
            sdk_size(p.size_bytes)
        );
        body = body.child(
            view()
                .w_full()
                .flex_col()
                .gap_1()
                .child(
                    text(p.name.clone())
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM),
                )
                .child(
                    text(info)
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                ),
        );
    }
    body.child(
        text(nsh_core::t!("settings.sdk_total", size = sdk_size(total)))
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD),
    )
}

fn review(screen: Screen, plan: store::SdkPlan) -> View {
    let license = signal(false);
    let accepted = signal(false);
    let cancel = signal(false);
    let owner = crate::plugins::app_owner();
    crate::modals::dismiss_on_escape(move || cancel.set(!cancel.get_untracked()));
    let disabled = move || !license.get() || !accepted.get() || store::sdk_busy();
    let body = summary(&plan);
    let first = element_ref();
    crate::projects::after_render(move || first.focus());
    modal_backdrop(
        tr("settings.sdk_setup"),
        modal_shell(670.)
            .test_id("sdk-setup")
            .child(heading("settings.sdk_setup"))
            .child(
                text(move || {
                    tr(if license.get() {
                        "settings.sdk_licenses"
                    } else {
                        "settings.sdk_confirmation"
                    })()
                })
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD),
            )
            .child(scroll().w_full().max_h(px(288.)).min_h(px(0.)).child(body))
            .child(when(move || license.get(), move || licenses(accepted)))
            .child(
                footer()
                    .child(
                        secondary_button(tr("modals.cancel"), move || cancel.set(true))
                            .test_id("sdk-cancel-setup"),
                    )
                    .child(
                        secondary_button(tr("modals.previous"), move || {
                            license.set(false);
                            accepted.set(false);
                        })
                        .test_id("sdk-previous")
                        .disabled(move || !license.get()),
                    )
                    .child(
                        primary_button(tr("modals.next"), move || license.set(true))
                            .test_id("sdk-next")
                            .element_ref(&first)
                            .disabled(move || license.get()),
                    )
                    .child(
                        primary_button(tr("wizard.finish"), move || {
                            if disabled() {
                                return;
                            }
                            let review = plan.clone();
                            screen.dialog.set(None);
                            owner.run(|| store::install_sdk_plan(review));
                        })
                        .test_id("sdk-finish")
                        .disabled(disabled),
                    ),
            )
            .child(when(
                move || cancel.get(),
                move || {
                    let no = element_ref();
                    crate::projects::after_render(move || no.focus());
                    crate::controls::modal_layer(
                        tr("settings.sdk_cancel_title"),
                        140,
                        modal_shell(420.)
                            .child(heading("settings.sdk_cancel_title"))
                            .child(text(tr("settings.sdk_confirm_cancel")).text_size(px(13.)))
                            .child(
                                footer()
                                    .child(
                                        secondary_button(tr("transfer.yes"), move || {
                                            screen.dialog.set(None)
                                        })
                                        .test_id("sdk-cancel-yes"),
                                    )
                                    .child(
                                        primary_button(tr("transfer.no"), move || {
                                            cancel.set(false)
                                        })
                                        .element_ref(&no)
                                        .test_id("sdk-cancel-no"),
                                    ),
                            ),
                    )
                },
            )),
    )
}
