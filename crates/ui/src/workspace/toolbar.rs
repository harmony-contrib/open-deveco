//! Responsive project, device and execution controls in the native title bar.
use super::*;

// Available title-bar space after native chrome, the system menu, extensions
// and the controls that only appear while a task or debug session is live.
const BUILD_WIDTH: f32 = 612.;
const FULL_WIDTH: f32 = 760.;
// Keep selectors readable before trading their space for text menus.
const EXPANDED_MENU_RESERVE: f32 = 920.;
const MENU_BUTTON_WIDTH: f32 = 30.;

pub(super) fn menu_bar_row() -> impl IntoElement {
    // Measure the content after NSH reserves the native window controls.
    let available = signal(0.);
    let mac = nsh_core::element::apple_keys();
    let plugin_width = signal(0.);
    let toolbar_visible = computed(store::toolbar_visible);
    // Reserve the full toolbar before expanding the system menu. Keep its
    // measured width across collapses so the smaller hamburger cannot trigger
    // another expansion at the same window width.
    let measured_menu = signal(None::<(LanguageOption, f32)>);
    let menu_width = computed(move || {
        if mac {
            return 0.;
        }
        let language = store::ui_language();
        let width = match measured_menu.get() {
            Some((lang, width)) if lang == language => width,
            _ if language == LanguageOption::Ru => 940.,
            _ => 640.,
        };
        let show_toolbar = toolbar_visible.get();
        let used_plugins = if show_toolbar { plugin_width.get() } else { 0. };
        let min_room = if show_toolbar {
            EXPANDED_MENU_RESERVE + width
        } else {
            width + 24.
        };
        if available.get() - used_plugins >= min_room {
            width
        } else {
            MENU_BUTTON_WIDTH
        }
    });
    // Measure contributed actions separately. Their visibility must not depend on
    // their own measured width, or crossing a breakpoint can flicker.
    let plugins = computed(move || available.get() - menu_width.get() >= BUILD_WIDTH);
    let room = computed(move || {
        available.get()
            - menu_width.get()
            - if plugins.get() {
                plugin_width.get()
            } else {
                0.
            }
    });
    // Give all variable-width selectors one budget. A long device serial
    // must never displace the project, the branch or the last utility.
    let usable = computed(move || {
        let debug = store::debug_active() && store::activity() != Some(Activity::Debug);
        let sync = matches!(store::activity(), Some(Activity::Sync | Activity::Packages));
        let stops = usize::from(store::build_busy())
            + usize::from(store::arkui_x::running())
            + usize::from(run_stop_visible());
        room.get() - 32. * (stops + usize::from(sync) + 3 * usize::from(debug)) as f32
    });
    let compact = computed(move || usable.get() < BUILD_WIDTH);
    let full = computed(move || usable.get() >= FULL_WIDTH);
    let spare = computed(move || usable.get() - if full.get() { FULL_WIDTH } else { BUILD_WIDTH });
    let project_width = computed(move || {
        if compact.get() {
            (usable.get() * 0.39).clamp(64., 174.)
        } else {
            (100. + spare.get() * 0.24).min(194.)
        }
    });
    let branch_width = computed(move || (88. + spare.get() * 0.15).min(184.));
    let system_menu = move || {
        when(
            move || !mac,
            move || {
                view().flex_shrink_0().child(
                    when(
                        move || menu_width.get() > MENU_BUTTON_WIDTH,
                        move || {
                            view()
                                .on_layout(move |bounds: &Bounds<Points>| {
                                    measured_menu
                                        .set(Some((store::ui_language(), bounds.size.width.0)))
                                })
                                .child(expanded_menu())
                        },
                    )
                    .otherwise(|| main_menu(Lucide::Menu)),
                )
            },
        )
    };
    crate::controls::viewport::title_bar(34.)
        .h(move || {
            nsh_core::element::desktop::title_bar().top.max(px(
                crate::theme::display::toolbar_height(toolbar_visible.get()),
            ))
        })
        .bg(|| theme().sidebar)
        .bg_linear_to_r()
        .gradient_from(move || {
            theme()
                .primary
                .opacity(if toolbar_visible.get() { 0.14 } else { 0. })
        })
        .gradient_to(|| theme().primary.opacity(0.))
        .gradient_to_position(nsh_core::geometry::percentage(0.34))
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            when(
                move || toolbar_visible.get(),
                move || {
                    view()
                        .test_id("workspace-toolbar")
                        .on_layout(move |bounds: &Bounds<Points>| {
                            available.set(bounds.size.width.0)
                        })
                        .flex_1()
                        .min_w(px(0.))
                        .px(move || {
                            px(if crate::theme::display::compact_mode() {
                                2.
                            } else {
                                4.
                            })
                        })
                        .flex_row()
                        .items_center()
                        .gap(move || px(crate::theme::display::toolbar_gap()))
                        .child(system_menu())
                        .child(
                            view()
                                .test_id("toolbar.project-group")
                                .flex_shrink_0()
                                .flex_row()
                                .items_center()
                                .gap(move || px(crate::theme::display::toolbar_group_gap()))
                                .child(project_menu(project_width))
                                .child(when(
                                    move || !compact.get(),
                                    move || crate::plugins::vcs::branch_menu(branch_width),
                                )),
                        )
                        .child(view().flex_1().min_w(px(0.)))
                        .child(when(
                            move || plugins.get(),
                            move || {
                                view()
                                    .flex_shrink_0()
                                    .on_layout(move |bounds: &Bounds<Points>| {
                                        plugin_width.set(bounds.size.width.0)
                                    })
                                    .child(crate::plugins::command_menu("toolbar"))
                            },
                        ))
                        .child(
                            when(
                                move || compact.get(),
                                move || {
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .child(device_menu(move || {
                                            px((usable.get() - project_width.get() - 132.)
                                                .clamp(58., 210.))
                                        }))
                                        .child(run_actions())
                                },
                            )
                            .otherwise(move || run_toolbar(spare)),
                        )
                        .child(view().flex_1().min_w(px(0.)))
                        .child(
                            when(
                                move || full.get(),
                                || {
                                    view()
                                        .test_id("toolbar.utilities")
                                        .flex_shrink_0()
                                        .flex_row()
                                        .items_center()
                                        .child(variant_menu())
                                        .children(
                                            super::toolbar_customize::active_items()
                                                .into_iter()
                                                .filter(|spec| spec.id == "signing.structure")
                                                .map(|spec| {
                                                    toolbar_action(
                                                        spec.icon,
                                                        spec.label_key,
                                                        spec.run,
                                                    )
                                                }),
                                        )
                                        .child(account_menu())
                                        .children(
                                            super::toolbar_customize::active_items()
                                                .into_iter()
                                                .filter(|spec| spec.id != "signing.structure")
                                                .map(|spec| {
                                                    toolbar_action(
                                                        spec.icon,
                                                        spec.label_key,
                                                        spec.run,
                                                    )
                                                }),
                                        )
                                        .child(super::toolbar_quick_add::toolbar_buttons())
                                        .child(settings_menu())
                                },
                            )
                            .otherwise(move || overflow(compact, plugins)),
                        )
                },
            )
            .otherwise(move || {
                view()
                    .test_id("workspace-titlebar")
                    .on_layout(move |bounds: &Bounds<Points>| available.set(bounds.size.width.0))
                    .flex_1()
                    .h_full()
                    .min_w(px(0.))
                    .px_2()
                    .flex_row()
                    .items_center()
                    .child(system_menu())
                    .child(when(
                        move || mac,
                        || {
                            crate::controls::viewport::centered_title().child(
                                text(store::project_name)
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(|| theme().muted_foreground)
                                    .truncate(),
                            )
                        },
                    ))
            }),
        )
        .child(super::toolbar_customize::dialog())
}

fn account_status_badge(
    status: &store::cloud::AccountStatus,
) -> (
    Lucide,
    AdaptiveColor,
    AdaptiveColor,
    SharedString,
    SharedString,
) {
    match status {
        store::cloud::AccountStatus::Unconfigured => (
            Lucide::User,
            theme().muted_foreground,
            theme().border,
            tr("cloud.account_unconfigured")(),
            if store::cloud::has_adapter_slot() {
                tr("cloud.setup")()
            } else {
                tr("agc.desktop")()
            },
        ),
        store::cloud::AccountStatus::Disconnected { .. } => (
            Lucide::CircleUser,
            theme().sidebar_foreground,
            theme().muted_foreground,
            tr("cloud.account_disconnected")(),
            tr("cloud.account_disconnected_hint")(),
        ),
        store::cloud::AccountStatus::Connected { account, .. } => (
            Lucide::UserCheck,
            crate::theme::success(),
            crate::theme::success(),
            SharedString::from(format!("{}: {account}", tr("cloud.account_connected")())),
            tr("cloud.account_connected_hint")(),
        ),
        store::cloud::AccountStatus::ExpiredOrFailed { reason, .. } => (
            Lucide::UserX,
            theme().destructive,
            theme().destructive,
            tr("cloud.account_attention")(),
            SharedString::from(reason.clone()),
        ),
    }
}

fn account_summary_identity(status: &store::cloud::AccountStatus) -> Option<SharedString> {
    match status {
        store::cloud::AccountStatus::Connected { account, .. } => {
            Some(SharedString::from(account.clone()))
        }
        store::cloud::AccountStatus::ExpiredOrFailed {
            account: Some(account),
            ..
        } => Some(SharedString::from(account.clone())),
        _ => None,
    }
}

fn account_summary_endpoint(status: &store::cloud::AccountStatus) -> Option<SharedString> {
    match status {
        store::cloud::AccountStatus::Unconfigured => None,
        store::cloud::AccountStatus::Disconnected { endpoint }
        | store::cloud::AccountStatus::Connected { endpoint, .. }
        | store::cloud::AccountStatus::ExpiredOrFailed { endpoint, .. } => endpoint
            .as_ref()
            .map(|path| SharedString::from(format!("{}: {path}", tr("cloud.account_endpoint")()))),
    }
}

fn account_tooltip_text() -> SharedString {
    let status = store::cloud::account_status();
    let (_, _, _, state_label, detail) = account_status_badge(&status);
    let mut lines = vec![format!("{}: {state_label}", tr("toolbar.account")())];
    if let Some(endpoint) = account_summary_endpoint(&status) {
        lines.push(endpoint.to_string());
    }
    if !detail.is_empty() {
        lines.push(detail.to_string());
    }
    SharedString::from(lines.join("\n"))
}

struct AccountActionSpec {
    id: &'static str,
    overflow_id: &'static str,
    icon: Lucide,
    tint: fn() -> AdaptiveColor,
    label_key: &'static str,
    disabled: bool,
    run: fn(),
}

fn account_action_specs(status: &store::cloud::AccountStatus) -> Vec<AccountActionSpec> {
    let busy = store::cloud::busy();
    let has_adapter = store::cloud::has_adapter_slot();
    let configured = store::cloud::configured();
    let mut actions = Vec::new();
    match status {
        store::cloud::AccountStatus::Unconfigured => {
            actions.push(AccountActionSpec {
                id: "toolbar.account.configure",
                overflow_id: "toolbar.overflow.account.configure",
                icon: Lucide::SlidersHorizontal,
                tint: || theme().muted_foreground,
                label_key: "agc.configure",
                disabled: false,
                run: store::cloud::open_settings,
            });
            actions.push(AccountActionSpec {
                id: "toolbar.account.open_cloud",
                overflow_id: "toolbar.overflow.account.open_cloud",
                icon: Lucide::Cloud,
                tint: || theme().muted_foreground,
                label_key: "cloud.open_cloud",
                disabled: false,
                run: store::cloud::open_panel,
            });
        }
        store::cloud::AccountStatus::Disconnected { .. } => {
            actions.push(AccountActionSpec {
                id: "toolbar.account.connect",
                overflow_id: "toolbar.overflow.account.connect",
                icon: Lucide::LogIn,
                tint: crate::theme::success,
                label_key: "cloud.connect",
                disabled: busy,
                run: store::cloud::connect,
            });
            actions.push(AccountActionSpec {
                id: "toolbar.account.open_cloud",
                overflow_id: "toolbar.overflow.account.open_cloud",
                icon: Lucide::Cloud,
                tint: || theme().muted_foreground,
                label_key: "cloud.open_cloud",
                disabled: false,
                run: store::cloud::open_panel,
            });
            if has_adapter {
                actions.push(AccountActionSpec {
                    id: "toolbar.account.configure",
                    overflow_id: "toolbar.overflow.account.configure",
                    icon: Lucide::SlidersHorizontal,
                    tint: || theme().muted_foreground,
                    label_key: "agc.configure",
                    disabled: false,
                    run: store::cloud::open_settings,
                });
            }
        }
        store::cloud::AccountStatus::Connected { .. } => {
            actions.push(AccountActionSpec {
                id: "toolbar.account.open_cloud",
                overflow_id: "toolbar.overflow.account.open_cloud",
                icon: Lucide::Cloud,
                tint: || theme().muted_foreground,
                label_key: "cloud.open_cloud",
                disabled: false,
                run: store::cloud::open_panel,
            });
            actions.push(AccountActionSpec {
                id: "toolbar.account.refresh",
                overflow_id: "toolbar.overflow.account.refresh",
                icon: Lucide::RefreshCw,
                tint: || theme().muted_foreground,
                label_key: "cloud.check_connection",
                disabled: busy,
                run: store::cloud::refresh_account,
            });
            if has_adapter {
                actions.push(AccountActionSpec {
                    id: "toolbar.account.configure",
                    overflow_id: "toolbar.overflow.account.configure",
                    icon: Lucide::SlidersHorizontal,
                    tint: || theme().muted_foreground,
                    label_key: "agc.configure",
                    disabled: false,
                    run: store::cloud::open_settings,
                });
            }
            actions.push(AccountActionSpec {
                id: "toolbar.account.sign_out",
                overflow_id: "toolbar.overflow.account.sign_out",
                icon: Lucide::LogOut,
                tint: || theme().destructive,
                label_key: "cloud.disconnect",
                disabled: busy,
                run: store::cloud::disconnect,
            });
        }
        store::cloud::AccountStatus::ExpiredOrFailed { account, .. } => {
            if configured {
                actions.push(AccountActionSpec {
                    id: "toolbar.account.connect",
                    overflow_id: "toolbar.overflow.account.connect",
                    icon: Lucide::LogIn,
                    tint: || theme().destructive,
                    label_key: "cloud.reconnect",
                    disabled: busy,
                    run: store::cloud::connect,
                });
            }
            if has_adapter || !configured {
                actions.push(AccountActionSpec {
                    id: "toolbar.account.configure",
                    overflow_id: "toolbar.overflow.account.configure",
                    icon: Lucide::SlidersHorizontal,
                    tint: || theme().muted_foreground,
                    label_key: "agc.configure",
                    disabled: false,
                    run: store::cloud::open_settings,
                });
            }
            actions.push(AccountActionSpec {
                id: "toolbar.account.open_cloud",
                overflow_id: "toolbar.overflow.account.open_cloud",
                icon: Lucide::Cloud,
                tint: || theme().muted_foreground,
                label_key: "cloud.open_cloud",
                disabled: false,
                run: store::cloud::open_panel,
            });
            if account.is_some() && configured {
                actions.push(AccountActionSpec {
                    id: "toolbar.account.sign_out",
                    overflow_id: "toolbar.overflow.account.sign_out",
                    icon: Lucide::LogOut,
                    tint: || theme().destructive,
                    label_key: "cloud.disconnect",
                    disabled: busy,
                    run: store::cloud::disconnect,
                });
            }
        }
    }
    actions
}

fn account_popover_action(
    spec: AccountActionSpec,
    btn_ref: ElementRef,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    let label = tr(spec.label_key);
    let a11y = label;
    let disabled = spec.disabled;
    crate::controls::button()
        .test_id(spec.id)
        .element_ref(&btn_ref)
        .accessibility_label(move || Some(a11y()))
        .disabled(move || disabled)
        .on_press(on_press)
        .min_h(px(28.))
        .w_full()
        .px_2()
        .py_1()
        .flex_row()
        .items_center()
        .gap_2()
        .rounded(px(4.))
        .cursor_pointer()
        .style_when(move || disabled, |s| s.opacity(0.45))
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| {
            s.bg(|| theme().accent)
                .outline(px(2.))
                .outline_color(|| theme().ring)
        })
        .child(
            view()
                .w(px(15.))
                .h(px(15.))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .child(lucide_icon(spec.icon, 13.5, move || color((spec.tint)()))),
        )
        .child(
            text(label)
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().popover_foreground),
        )
}

fn account_menu() -> impl IntoElement {
    let shown = signal(false);
    let trigger_focused = signal(false);
    let pointer_opening = stored(false);
    let pending_focus = signal(false);
    let action_refs = stored(Vec::<(ElementRef, bool)>::new());
    let focused_action = signal(None::<usize>);
    let status = computed(store::cloud::account_status);

    let focus_first_enabled = move || {
        if !pending_focus.get_untracked() {
            return;
        }
        let target = action_refs.with(|items| {
            items
                .iter()
                .find(|(_, disabled)| !*disabled)
                .map(|(elem, _)| *elem)
        });
        if let Some(elem) = target {
            pending_focus.set(false);
            elem.focus();
        }
    };

    effect(move || {
        if !trigger_focused.get() || shown.get() {
            return;
        }
        for key in ["down", "up"] {
            nsh_core::element::on_key_with(
                key,
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::NotEditing,
                    repeat: false,
                    for_focus: true,
                    ..Default::default()
                },
                move |_| {
                    pending_focus.set(true);
                    shown.set(true);
                },
            );
        }
    });

    effect(move || {
        if !shown.get() {
            focused_action.set(None);
            pending_focus.set(false);
            action_refs.replace(Vec::new());
            return;
        }
        for (key, forward, edge_first) in [
            ("down", Some(true), true),
            ("up", Some(false), false),
            ("home", None, true),
            ("end", None, false),
        ] {
            nsh_core::element::on_key_with(
                key,
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::NotEditing,
                    repeat: matches!(key, "up" | "down"),
                    ..Default::default()
                },
                move |_| {
                    let next = action_refs.with(|items| {
                        let enabled: Vec<(usize, ElementRef)> = items
                            .iter()
                            .enumerate()
                            .filter(|(_, (_, disabled))| !*disabled)
                            .map(|(i, (elem, _))| (i, *elem))
                            .collect();
                        if enabled.is_empty() {
                            return None;
                        }
                        let current = focused_action
                            .get_untracked()
                            .and_then(|pos| enabled.iter().position(|(i, _)| *i == pos));
                        let idx = match forward {
                            Some(true) => current.map_or(0, |p| (p + 1) % enabled.len()),
                            Some(false) => current.map_or(enabled.len() - 1, |p| {
                                (p + enabled.len() - 1) % enabled.len()
                            }),
                            None => {
                                if edge_first {
                                    0
                                } else {
                                    enabled.len() - 1
                                }
                            }
                        };
                        Some(enabled[idx].1)
                    });
                    if let Some(elem) = next {
                        elem.focus();
                    }
                },
            );
        }
    });

    let close_and = move |action: fn()| {
        shown.set(false);
        action();
    };

    popup(Placement::Bottom)
        .align(Align::End)
        .open(move || Some(shown.get()))
        .on_open_change(move |event: &nsh_base::PopoverEvent| {
            if let nsh_base::PopoverEvent::OpenChange(value, _) = event {
                let was_pointer = pointer_opening.replace(false);
                shown.set(*value);
                if *value && !was_pointer && trigger_focused.get_untracked() {
                    pending_focus.set(true);
                }
            }
        })
        .on_open(focus_first_enabled)
        .trigger(
            view()
                .test_id("toolbar.account")
                .accessible(true)
                .focusable(true)
                .role(nsh_core::AccessibilityRole::Button)
                .label(move || {
                    let s = status.get();
                    let (_, _, _, label, _) = account_status_badge(&s);
                    SharedString::from(format!("{}: {label}", tr("toolbar.account")()))
                })
                .tooltip(hint_tooltip(account_tooltip_text))
                .cursor_pointer()
                .relative()
                .w(px(30.))
                .h(px(30.))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(|| theme().radius)
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| {
                    s.bg(|| theme().accent)
                        .outline(px(2.))
                        .outline_color(|| theme().ring)
                })
                .on_focus(move || trigger_focused.set(true))
                .on_blur(move || trigger_focused.set(false))
                .on_press_down(move |event: &nsh_core::PressEvent| {
                    pointer_opening.replace(event.clicks > 0);
                })
                .child(lucide_icon(
                    move || account_status_badge(&status.get()).0,
                    17.,
                    move || color(account_status_badge(&status.get()).1),
                ))
                .child(
                    view()
                        .test_id("toolbar.account.status")
                        .absolute()
                        .bottom(px(3.))
                        .right(px(3.))
                        .size(px(7.))
                        .rounded(px(999.))
                        .border_1()
                        .border_color(|| theme().sidebar)
                        .bg(move || account_status_badge(&status.get()).2),
                ),
        )
        .child(when(
            move || shown.get(),
            move || {
                view()
                    .test_id("toolbar.account.popover")
                    .w(px(292.))
                    .p_2()
                    .rounded(|| theme().radius)
                    .bg(|| theme().popover)
                    .border_1()
                    .border_color(|| theme().border)
                    .shadow_md()
                    .flex_col()
                    .gap_1p5()
                    .child({
                        let snapshot = status;
                        view()
                            .test_id("toolbar.account.summary")
                            .w_full()
                            .px_2()
                            .py_1p5()
                            .flex_col()
                            .gap_1()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .child(lucide_icon(
                                        move || account_status_badge(&snapshot.get()).0,
                                        14.,
                                        move || color(account_status_badge(&snapshot.get()).1),
                                    ))
                                    .child(
                                        text(move || account_status_badge(&snapshot.get()).3)
                                            .flex_1()
                                            .min_w(px(0.))
                                            .truncate()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(|| theme().popover_foreground),
                                    ),
                            )
                            .child(when(
                                move || account_summary_identity(&snapshot.get()).is_some(),
                                move || {
                                    text(move || {
                                        account_summary_identity(&snapshot.get())
                                            .unwrap_or_default()
                                    })
                                    .test_id("toolbar.account.identity")
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(|| theme().popover_foreground)
                                },
                            ))
                            .child(when(
                                move || account_summary_endpoint(&snapshot.get()).is_some(),
                                move || {
                                    text(move || {
                                        account_summary_endpoint(&snapshot.get())
                                            .unwrap_or_default()
                                    })
                                    .test_id("toolbar.account.endpoint")
                                    .text_size(px(11.))
                                    .text_color(|| theme().muted_foreground)
                                },
                            ))
                            .child(
                                text(move || account_status_badge(&snapshot.get()).4)
                                    .test_id("toolbar.account.detail")
                                    .text_size(px(11.5))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || {
                                        if matches!(
                                            snapshot.get(),
                                            store::cloud::AccountStatus::ExpiredOrFailed { .. }
                                        ) {
                                            theme().destructive
                                        } else {
                                            theme().muted_foreground
                                        }
                                    }),
                            )
                    })
                    .child(menu_divider())
                    .child(
                        view()
                            .test_id("toolbar.account.actions")
                            .w_full()
                            .flex_col()
                            .gap_0p5()
                            .child(dynamic(move || {
                                let current = status.get();
                                let specs = account_action_specs(&current);
                                let mut refs = Vec::with_capacity(specs.len());
                                let mut entries = Vec::with_capacity(specs.len());
                                for (idx, spec) in specs.into_iter().enumerate() {
                                    let btn_ref = element_ref();
                                    btn_ref.on_focus_in(move || focused_action.set(Some(idx)));
                                    btn_ref.on_focus_out(move || {
                                        if focused_action.get_untracked() == Some(idx) {
                                            focused_action.set(None);
                                        }
                                    });
                                    refs.push((btn_ref, spec.disabled));
                                    let run = spec.run;
                                    entries.push(
                                        account_popover_action(spec, btn_ref, move || {
                                            close_and(run)
                                        })
                                        .into_element(),
                                    );
                                }
                                action_refs.replace(refs);
                                if pending_focus.get_untracked() {
                                    crate::projects::after_render(focus_first_enabled);
                                }
                                entries
                            })),
                    )
            },
        ))
}

fn account_overflow_submenu() -> impl IntoElement {
    let summary_label = || {
        let status = store::cloud::account_status();
        let (_, _, _, state_label, _) = account_status_badge(&status);
        SharedString::from(format!("{} — {state_label}", tr("toolbar.account")()))
    };
    context_submenu(
        Some(Lucide::User),
        summary_label,
        [dynamic(|| {
            let current = store::cloud::account_status();
            let (_, _, _, status_label, detail) = account_status_badge(&current);
            let mut items = vec![config_menu_section_header(status_label).into_element()];
            if !detail.is_empty() {
                items.push(
                    view()
                        .px_2()
                        .py_0p5()
                        .child(
                            text(detail)
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground)
                                .max_w(px(220.)),
                        )
                        .into_element(),
                );
            }
            items.push(menu_divider().into_element());
            for spec in account_action_specs(&current) {
                let disabled = spec.disabled;
                items.push(
                    icon_menu_action(Some(spec.icon), tr(spec.label_key), None, spec.run)
                        .test_id(spec.overflow_id)
                        .disabled(move || disabled)
                        .into_element(),
                );
            }
            items
        })
        .into_element()],
    )
}

#[derive(Clone, Copy)]
enum SettingsAction {
    RunAnything,
    Preferences,
    Plugins,
}

struct SettingsMenuSpec {
    icon: Option<Lucide>,
    label_key: &'static str,
    dropdown_id: &'static str,
    overflow_id: &'static str,
    action: SettingsAction,
}

const SETTINGS_MENU_ITEMS: &[SettingsMenuSpec] = &[
    SettingsMenuSpec {
        icon: Some(Lucide::Terminal),
        label_key: "toolbar.run_anything",
        dropdown_id: "toolbar.settings.run_anything",
        overflow_id: "toolbar.overflow.run_anything",
        action: SettingsAction::RunAnything,
    },
    SettingsMenuSpec {
        icon: Some(Lucide::Settings),
        label_key: "menu.settings",
        dropdown_id: "toolbar.settings.preferences",
        overflow_id: "toolbar.overflow.settings",
        action: SettingsAction::Preferences,
    },
    SettingsMenuSpec {
        icon: Some(Lucide::Blocks),
        label_key: "plugins.title",
        dropdown_id: "toolbar.settings.plugins",
        overflow_id: "toolbar.overflow.plugins",
        action: SettingsAction::Plugins,
    },
];

fn settings_menu_entries(overflow_menu: bool) -> Vec<AnyElement> {
    let mut entries = Vec::with_capacity(SETTINGS_MENU_ITEMS.len() * 2 + 10);
    for (idx, spec) in SETTINGS_MENU_ITEMS.iter().enumerate() {
        if idx > 0 {
            entries.push(menu_divider().into_element());
        }
        let action = spec.action;
        let item_id = if overflow_menu {
            spec.overflow_id
        } else {
            spec.dropdown_id
        };
        entries.push(
            command_menu_action(spec.icon, spec.label_key, move || match action {
                SettingsAction::RunAnything => crate::modals::run_anything::open_after_menu(),
                SettingsAction::Preferences => store::open_preferences(),
                SettingsAction::Plugins => store::open_plugin_settings(),
            })
            .test_id(item_id)
            .into_element(),
        );
    }
    let (theme_id, theme_prefix) = if overflow_menu {
        ("toolbar.overflow.theme", "toolbar.overflow.theme")
    } else {
        ("toolbar.settings.theme", "toolbar.settings.theme")
    };
    entries.push(menu_divider().into_element());
    entries.push(
        crate::controls::context_submenu_with_id(
            theme_id,
            Some(Lucide::Palette),
            tr("appearance.theme"),
            crate::theme::quick_menu_entries(theme_prefix),
        )
        .into_element(),
    );
    let (keymap_id, keymap_prefix) = if overflow_menu {
        ("toolbar.overflow.keymap", "toolbar.overflow.keymap")
    } else {
        ("toolbar.settings.keymap", "toolbar.settings.keymap")
    };
    entries.push(menu_divider().into_element());
    entries.push(
        crate::controls::context_submenu_with_id(
            keymap_id,
            Some(Lucide::Keyboard),
            tr("workbench.keymap"),
            crate::workbench::keymap_quick_menu_entries(keymap_prefix),
        )
        .into_element(),
    );
    let (view_mode_id, view_mode_prefix) = if overflow_menu {
        ("toolbar.overflow.view_mode", "toolbar.overflow.view_mode")
    } else {
        ("toolbar.settings.view_mode", "toolbar.settings.view_mode")
    };
    entries.push(menu_divider().into_element());
    entries.push(
        crate::controls::context_submenu_with_id(
            view_mode_id,
            Some(Lucide::Eye),
            tr("stripe.view_mode"),
            crate::app_menu::view_mode_quick_menu_entries(view_mode_prefix),
        )
        .into_element(),
    );
    let (add_id, add_prefix) = if overflow_menu {
        ("toolbar.overflow.add_action", "toolbar.overflow.add_action")
    } else {
        ("toolbar.settings.add_action", "toolbar.settings.add_action")
    };
    entries.push(menu_divider().into_element());
    entries.push(
        crate::controls::context_submenu_with_id(
            add_id,
            Some(Lucide::Plus),
            tr("toolbar.quick_add_submenu"),
            super::toolbar_quick_add::submenu_entries(add_prefix),
        )
        .into_element(),
    );
    let customize_id = if overflow_menu {
        "toolbar.overflow.customize"
    } else {
        "toolbar.settings.customize"
    };
    entries.push(menu_divider().into_element());
    entries.push(
        command_menu_action(
            Some(Lucide::SlidersHorizontal),
            "toolbar.customize_action",
            super::toolbar_customize::open_dialog,
        )
        .test_id(customize_id)
        .into_element(),
    );
    entries
}

pub(super) fn settings_menu() -> impl IntoElement {
    popup_menu()
        .align(Align::End)
        .trigger(
            view()
                .test_id("menu.settings")
                .accessible(true)
                .focusable(true)
                .label(tr("toolbar.ide_settings"))
                .tooltip(hint_tooltip(tr("toolbar.ide_settings")))
                .cursor_pointer()
                .w(px(30.))
                .h(px(30.))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(|| theme().radius)
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| {
                    s.bg(|| theme().accent)
                        .outline(px(2.))
                        .outline_color(|| theme().ring)
                })
                .child(lucide_icon(Lucide::Settings, 17., || {
                    color(theme().sidebar_foreground)
                })),
        )
        .children(settings_menu_entries(false))
}

fn settings_overflow_submenu() -> impl IntoElement {
    context_submenu(
        Some(Lucide::Settings),
        tr("toolbar.ide_settings"),
        settings_menu_entries(true),
    )
}

fn overflow(compact: Memo<bool>, plugins: Memo<bool>) -> impl IntoElement {
    popup_menu()
        .align(Align::End)
        .trigger(
            view()
                .test_id("toolbar.overflow")
                .accessible(true)
                .focusable(true)
                .label(tr("toolbar.overflow"))
                .tooltip(hint_tooltip(tr("toolbar.overflow")))
                .cursor_pointer()
                .size(px(30.))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(|| theme().radius)
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .child(lucide_icon(Lucide::ChevronsRight, 18., || {
                    color(theme().sidebar_foreground)
                })),
        )
        .child(when(move || compact.get(), compact_items))
        .child(context_submenu(
            Some(Lucide::Layers),
            tr("run_config.product_menu"),
            variant_items(),
        ))
        .child(menu_divider())
        .children(
            super::toolbar_customize::active_items()
                .into_iter()
                .filter(|spec| spec.id == "signing.structure")
                .map(|spec| command_menu_action(Some(spec.icon), spec.label_key, spec.run)),
        )
        .child(account_overflow_submenu())
        .children(
            super::toolbar_customize::active_items()
                .into_iter()
                .filter(|spec| spec.id != "signing.structure")
                .map(|spec| command_menu_action(Some(spec.icon), spec.label_key, spec.run)),
        )
        .child(settings_overflow_submenu())
        .child(when(
            move || !plugins.get(),
            || {
                dynamic(|| {
                    crate::plugins::main_menu("toolbar")
                        .into_iter()
                        .map(|(label, enabled, run)| {
                            crate::app_menu::command(label, enabled, run).custom()
                        })
                        .collect::<Vec<_>>()
                })
            },
        ))
}

fn compact_items() -> impl IntoElement {
    view()
        .flex_col()
        .child(context_submenu(
            Some(Lucide::GitBranch),
            tr("vcs.toolbar_label"),
            [
                dynamic(|| {
                    use crate::plugins::vcs::{
                        graph,
                        workflows::{self, Dialog},
                    };
                    if store::git::selected().is_some() {
                        vec![
                            command_menu_action(None, "vcs.branches", || graph::open(None))
                                .into_element(),
                            command_menu_action(None, "vcs.checkout", || {
                                workflows::show(Dialog::Checkout)
                            })
                            .into_element(),
                            command_menu_action(None, "vcs.operations", || {
                                workflows::show(Dialog::Operations)
                            })
                            .into_element(),
                        ]
                    } else {
                        vec![
                            command_menu_action(None, "vcs.init", || graph::open(None))
                                .into_element(),
                        ]
                    }
                })
                .into_element(),
                command_menu_action(None, "vcs.attach", store::attach_folders).into_element(),
                command_menu_action(None, "vcs.refresh_roots", store::git::rescan).into_element(),
            ],
        ))
        .child(
            command_menu_action(Some(Lucide::RefreshCw), "toolbar.sync", store::trigger_sync)
                .disabled(store::build_busy),
        )
        .child(context_submenu(
            Some(Lucide::Hammer),
            tr("toolbar.build"),
            build_items(),
        ))
        .child(when(store::arkui_x::running, || {
            command_menu_action(Some(Lucide::Square), "cross.stop", store::arkui_x::stop)
        }))
        .child(when(store::build_busy, || {
            command_menu_action(
                Some(Lucide::Square),
                "panels.build_cancel",
                store::cancel_active_build,
            )
            .disabled(store::cancelling)
        }))
        .child(when(run_stop_visible, || {
            command_menu_action(
                Some(Lucide::Square),
                "run_output.stop",
                store::run_output::stop,
            )
            .disabled(store::run_output::stopping)
        }))
        .child(context_submenu(
            Some(Lucide::AppWindow),
            tr("run_config.title"),
            [
                dynamic(|| {
                    profiles::summaries()
                        .into_iter()
                        .map(|c| {
                            let index = c.index;
                            icon_menu_radio_action(
                                move || c.active,
                                c.name,
                                move || profiles::choose(index),
                            )
                            .into_element()
                        })
                        .collect::<Vec<_>>()
                })
                .into_element(),
                menu_divider().into_element(),
                active_config_section_header().into_element(),
                active_config_edit_action("toolbar.overflow.config-edit").into_element(),
                active_config_delete_action("toolbar.overflow.config-delete").into_element(),
                menu_divider().into_element(),
                command_menu_action(
                    Some(Lucide::SlidersHorizontal),
                    "run_config.edit",
                    profiles::open,
                )
                .into_element(),
            ],
        ))
        .child(attach_menu_action())
        .children(secondary_actions())
}

// These actions belong to the run group. Keep them in More Actions on
// desktop and in the same order in the compact overflow.
fn secondary_actions() -> Vec<AnyElement> {
    vec![
        command_menu_action(
            Some(Lucide::Gauge),
            "toolbar.profile",
            store::trigger_profiler,
        )
        .test_id("toolbar.profile")
        .into_element(),
        command_menu_action(
            Some(Lucide::RotateCw),
            "debugger.apply_code",
            store::apply_changes,
        )
        .test_id("toolbar.apply-code")
        .disabled(|| !store::can_reload())
        .into_element(),
        command_menu_action(
            Some(Lucide::RefreshCw),
            "debugger.apply_restart",
            store::apply_changes_and_restart,
        )
        .test_id("toolbar.apply-restart")
        .disabled(|| !store::can_reload())
        .into_element(),
        command_menu_action(
            Some(Lucide::ShieldCheck),
            "toolbar.lint",
            store::trigger_lint,
        )
        .test_id("toolbar.lint")
        .into_element(),
    ]
}

fn run_toolbar(spare: Memo<f32>) -> impl IntoElement {
    view()
        .test_id("toolbar.execution")
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap_0p5()
        .child(when(
            || matches!(store::activity(), Some(Activity::Sync | Activity::Packages)),
            || {
                task_action(
                    Lucide::RefreshCw,
                    "toolbar.sync",
                    store::trigger_sync,
                    |job| matches!(job, Some(Activity::Sync | Activity::Packages)),
                )
            },
        ))
        .child(build_menu())
        .child(when(store::arkui_x::running, || {
            toolbar_action(Lucide::Square, "cross.stop", store::arkui_x::stop)
        }))
        .child(when(store::build_busy, || {
            toolbar_action(
                Lucide::Square,
                "panels.build_cancel",
                store::cancel_active_build,
            )
            .disabled(store::cancelling)
        }))
        .child(
            view()
                .w(move || px(crate::theme::display::toolbar_divider_gap()))
                .flex_shrink_0(),
        )
        .child(module_config_menu(move || {
            px((84. + spare.get() * 0.16).clamp(84., 174.))
        }))
        .child(device_menu(move || {
            px((100. + spare.get() * 0.45).clamp(100., 360.))
        }))
        .child(run_actions())
        .child(attach_action())
        .child(config_more_menu())
}

pub(super) fn config_menu_section_header(
    name: impl IntoReactive<SharedString>,
) -> impl IntoElement {
    let name = name.into_reactive();
    let has_name = name.clone().map(|s| !s.is_empty());
    view()
        .px_2()
        .py_1()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            text(tr("run_config.configuration"))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        )
        .child(when(has_name, move || {
            text(name.clone())
                .text_size(px(11.5))
                .text_color(|| theme().popover_foreground)
                .max_w(px(160.))
                .truncate()
        }))
}

pub(super) fn config_menu_edit_action(
    id: impl Into<SharedString>,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    let id: SharedString = id.into();
    crate::controls::icon_menu_action(
        Some(Lucide::Pencil),
        tr("run_config.edit_active"),
        None,
        on_select,
    )
    .test_id(id.as_ref())
    .disabled(disabled)
}

fn config_delete_detail_for(
    reason: &std::sync::Arc<dyn Fn() -> Option<&'static str>>,
) -> SharedString {
    match reason() {
        Some(key) => nsh_core::t!(key).into(),
        None => SharedString::default(),
    }
}

pub(super) fn config_menu_delete_action(
    id: impl Into<SharedString>,
    reason: impl Fn() -> Option<&'static str> + 'static,
    can_delete: impl Fn() -> bool + 'static,
    on_select: impl Fn() + 'static,
) -> impl IntoElement {
    let id: SharedString = id.into();
    let detail_id = id.clone();
    let reason: std::sync::Arc<dyn Fn() -> Option<&'static str>> = std::sync::Arc::new(reason);
    let reason_check = reason.clone();
    let can_delete = computed(can_delete);
    let select_disabled = std::sync::Arc::new(on_select);
    let select_enabled = select_disabled.clone();
    when(
        move || reason_check().is_some(),
        move || {
            let on_disabled = select_disabled.clone();
            let reason_detail = reason.clone();
            crate::controls::icon_menu_action_detail(
                Some(Lucide::Trash),
                tr("run_config.delete"),
                move || config_delete_detail_for(&reason_detail),
                move || on_disabled(),
            )
            .test_id(detail_id.as_ref())
            .disabled(|| true)
        },
    )
    .otherwise(move || {
        let on_enabled = select_enabled.clone();
        crate::controls::menu_action_row(
            lucide_icon(Lucide::Trash, 13.0, move || {
                if can_delete.get() {
                    color(theme().destructive)
                } else {
                    color(theme().muted_foreground)
                }
            }),
            tr("run_config.delete"),
            "",
            move || on_enabled(),
        )
        .test_id(id.as_ref())
        .disabled(move || !can_delete.get())
    })
}

fn active_config_section_header() -> impl IntoElement {
    config_menu_section_header(|| SharedString::from(profiles::active_name()))
}

fn active_config_edit_action(id: &'static str) -> nsh_base::MenuItemElement {
    config_menu_edit_action(id, || !profiles::can_edit_active(), profiles::edit_active)
}

fn active_config_delete_action(id: &'static str) -> impl IntoElement {
    config_menu_delete_action(
        id,
        profiles::delete_disabled_reason,
        profiles::can_delete_active,
        profiles::request_delete_active,
    )
}

fn config_more_menu() -> impl IntoElement {
    popup_menu()
        .trigger(
            view()
                .test_id("toolbar.config-more")
                .accessible(true)
                .focusable(true)
                .label(tr("toolbar.more_actions"))
                .cursor_pointer()
                .min_w(px(28.))
                .min_h(px(28.))
                .py_1()
                .px_1p5()
                .gap_0p5()
                .flex_row()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(|| theme().radius)
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(tr("toolbar.more_actions")))
                .child(lucide_icon(Lucide::EllipsisVertical, 15.5, || {
                    color(theme().sidebar_foreground)
                })),
        )
        .child(active_config_section_header())
        .child(active_config_edit_action("toolbar.config-more.edit"))
        .child(active_config_delete_action("toolbar.config-more.delete"))
        .child(menu_divider())
        .children(secondary_actions())
}

fn attach_disabled() -> bool {
    store::build_busy() || store::debug_active()
}

fn attach_reason() -> SharedString {
    if store::debug_active() {
        nsh_core::t!("attach.session_active").into()
    } else if store::build_busy() {
        let label = store::progress_label();
        if label.is_empty() {
            nsh_core::t!("attach.busy_task").into()
        } else {
            label
        }
    } else if store::selected_online_device().is_none() {
        nsh_core::t!("status.no_hdc_device").into()
    } else {
        SharedString::default()
    }
}

fn attach_hint() -> SharedString {
    let base = crate::controls::action_hint("attach.menu")();
    let reason = attach_reason();
    if reason.is_empty() {
        base
    } else {
        format!("{base} — {reason}").into()
    }
}

fn attach_action() -> impl IntoElement {
    toolbar_action_with_hint(
        Lucide::Link,
        "attach.menu",
        tr("attach.menu"),
        hint_tooltip(attach_hint),
        crate::windows::attach::open,
    )
    .disabled(attach_disabled)
}

fn attach_menu_action() -> impl IntoElement {
    when(
        || {
            store::build_busy()
                || store::debug_active()
                || store::selected_online_device().is_none()
        },
        || {
            crate::controls::icon_menu_action_detail(
                Some(Lucide::Link),
                tr("attach.menu"),
                attach_reason,
                crate::windows::attach::open,
            )
            .test_id("attach.menu")
            .disabled(attach_disabled)
        },
    )
    .otherwise(|| {
        command_menu_action(
            Some(Lucide::Link),
            "attach.menu",
            crate::windows::attach::open,
        )
        .test_id("attach.menu")
    })
}

fn run_stop_visible() -> bool {
    !store::build_busy()
        && !store::debug_active()
        && !store::arkui_x::running()
        && (store::run_output::can_stop() || store::run_output::stopping())
}

fn run_stop_label() -> SharedString {
    nsh_core::t!(if store::run_output::stopping() {
        "run_output.stopping"
    } else {
        "run_output.stop"
    })
    .into()
}

pub(super) fn run_actions() -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_0p5()
        .child(task_action(
            Lucide::Play,
            "toolbar.run",
            store::trigger_run,
            |job| job == Some(Activity::Run),
        ))
        .child(when(run_stop_visible, || {
            toolbar_action_with_hint(
                Lucide::Square,
                "toolbar.run_stop",
                run_stop_label,
                hint_tooltip(run_stop_label),
                store::run_output::stop,
            )
            .disabled(store::run_output::stopping)
        }))
        .child(task_action(
            Lucide::Bug,
            "toolbar.debug",
            store::trigger_debug,
            |job| job == Some(Activity::Debug),
        ))
        .child(when(
            || store::debug_active() && store::activity() != Some(Activity::Debug),
            || {
                view()
                    .flex_row()
                    .items_center()
                    .gap_0p5()
                    .child(
                        when(store::can_resume, || {
                            toolbar_action(
                                Lucide::Play,
                                "panels.debug_continue",
                                store::debug_continue,
                            )
                        })
                        .otherwise(|| {
                            toolbar_action(Lucide::Pause, "panels.debug_pause", store::debug_pause)
                                .disabled(|| !store::can_pause())
                        }),
                    )
                    .child(
                        toolbar_action(Lucide::Square, "panels.debug_stop", store::stop_debugging)
                            .disabled(|| !store::can_stop_debugging()),
                    )
                    .child(when(store::debug_sessions::can_rerun, || {
                        toolbar_action(
                            Lucide::RotateCcw,
                            "run_tabs.rerun",
                            store::debug_sessions::rerun,
                        )
                    }))
            },
        ))
}

pub(super) fn build_menu() -> impl IntoElement {
    let building = || {
        matches!(
            store::activity(),
            Some(Activity::Build(_) | Activity::Native(_))
        )
    };
    // Analysis commands stay usable during a job. Keep the popup mounted
    // when the job finishes and only swap the hammer for its progress marker.
    popup_menu()
        .offset(px(4.))
        .popup_style(|s| {
            s.p_1()
                .min_w(px(248.))
                .rounded(|| theme().radius)
                .bg(|| theme().popover)
                .border_1()
                .border_color(|| theme().border)
                .shadow_md()
        })
        .trigger(
            view()
                .accessible(true)
                .focusable(true)
                .label(tr("toolbar.build"))
                .cursor_pointer()
                .relative()
                .min_w(px(30.))
                .min_h(px(30.))
                .py_1()
                .px_1p5()
                .flex_row()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(|| theme().radius)
                .style_when(building, |s| s.bg(|| theme().ring.opacity(0.12)))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip_with_shortcut("toolbar.build"))
                .child(
                    when(building, || {
                        view()
                            .test_id("toolbar.build.progress")
                            .accessible(true)
                            .label(store::progress_label)
                            .child(spinner_icon(17., || color(theme().ring)))
                    })
                    .otherwise(|| {
                        view().test_id("toolbar.build").child(lucide_icon(
                            Lucide::Hammer,
                            16.5,
                            || color(theme().sidebar_foreground),
                        ))
                    }),
                )
                .child(view().absolute().right_0().bottom_0().child(lucide_icon(
                    Lucide::ChevronDown,
                    10.,
                    || color(theme().muted_foreground),
                ))),
        )
        .children(build_items())
}

fn build_targets() -> impl IntoElement {
    let targets = computed(store::arkui_x::targets);
    dynamic(move || {
        context_submenu(
            Some(Lucide::Package),
            tr("run_config.build_as"),
            targets.get().into_iter().map(|target| {
                icon_menu_action(
                    Some(Lucide::Package),
                    store::arkui_x::label(target),
                    None,
                    move || store::build_as(target),
                )
                .disabled(store::build_busy)
                .into_element()
            }),
        )
        .into_element()
    })
}

fn build_items() -> Vec<AnyElement> {
    let mut items = vec![
        project_menu_heading("toolbar.build_menu").into_element(),
        crate::controls::menu_action_row(
            lucide_icon(Lucide::Hammer, 13., || color(theme().muted_foreground)),
            || {
                SharedString::from(format!(
                    "{} '{}'",
                    nsh_core::t!("toolbar.build_module"),
                    store::selected_module_label()
                ))
            },
            || crate::controls::command_shortcut_label("menu.build_target"),
            store::trigger_build,
        )
        .disabled(store::build_busy)
        .into_element(),
        build_targets().into_element(),
        command_menu_action(
            Some(Lucide::RefreshCw),
            "menu.sync_project",
            store::trigger_sync,
        )
        .test_id("toolbar.sync")
        .disabled(store::build_busy)
        .into_element(),
        menu_divider().into_element(),
    ];
    items.extend(build_packaging_and_analysis_items());
    items.push(native_actions());
    items
}

fn variant_menu() -> impl IntoElement {
    popup_menu()
        .trigger(
            view()
                .test_id("select-product")
                .accessible(true)
                .focusable(true)
                .cursor_pointer()
                .label(tr("run_config.product_menu"))
                .tooltip(hint_tooltip(profiles::summary))
                .min_w(px(30.))
                .min_h(px(30.))
                .py_1()
                .px_1p5()
                .gap_1()
                .flex_row()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(|| theme().radius)
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .child(lucide_icon(Lucide::LocateFixed, 17., || {
                    color(theme().sidebar_foreground)
                })),
        )
        .children(variant_items())
}

fn variant_items() -> Vec<AnyElement> {
    let variants = computed(profiles::variants);
    vec![
        project_menu_heading("run_config.product_menu").into_element(),
        dynamic(move || {
            variants
                .get()
                .into_iter()
                .map(|(product, target)| {
                    let selected_product = product.clone();
                    let selected_target = target.clone();
                    crate::controls::context_menu_radio_action(
                        move || profiles::selected_variant(&selected_product, &selected_target),
                        format!("{product} · {target}"),
                        None,
                        || false,
                        move || profiles::switch_variant(&product, &target),
                    )
                    .into_element()
                })
                .collect::<Vec<_>>()
        })
        .into_element(),
        menu_divider().into_element(),
        dynamic(|| {
            [
                (BuildMode::Debug, "run_config.debug"),
                (BuildMode::Release, "run_config.release"),
            ]
            .into_iter()
            .map(|(mode, key)| {
                let selected_mode = mode.clone();
                crate::controls::context_menu_radio_action(
                    move || profiles::mode() == selected_mode,
                    tr(key),
                    None,
                    || false,
                    move || profiles::set_mode(mode.clone()),
                )
                .into_element()
            })
            .collect::<Vec<_>>()
        })
        .into_element(),
        icon_menu_action(
            Some(Lucide::ShieldCheck),
            profiles::sign_action,
            None,
            profiles::toggle_sign,
        )
        .into_element(),
        menu_divider().into_element(),
        build_targets().into_element(),
        command_menu_action(Some(Lucide::Eraser), "run_config.clean", store::clean)
            .disabled(store::build_busy)
            .into_element(),
        command_menu_action(Some(Lucide::RotateCw), "run_config.rebuild", store::rebuild)
            .disabled(store::build_busy)
            .into_element(),
        command_menu_action(
            Some(Lucide::SlidersHorizontal),
            "run_config.edit",
            profiles::open,
        )
        .into_element(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::platform::Os;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;

    #[component]
    fn ToolbarHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(Default::default());
        view()
            .w_full()
            .flex_col()
            .child(menu_bar_row())
            .child(when(store::show_settings_modal, || text("settings opened")))
            .child(when(store::analysis::visible, || text("analysis opened")))
            .child(when(
                || {
                    BottomTab::Profiler.visible()
                        && store::active_bottom_tab() == BottomTab::Profiler
                },
                || text("profiler opened"),
            ))
            .child(
                view()
                    .flex_row()
                    .children(
                        [
                            ("Sync", Activity::Sync),
                            ("Build", Activity::Build(open_deveco_core::BuildTask::Build)),
                            ("Run", Activity::Run),
                            ("Test", Activity::Tests),
                        ]
                        .map(|(name, job)| {
                            crate::controls::secondary_button(name, move || {
                                store::simulate(Some(job), None);
                                store::analysis::hide(true);
                            })
                        }),
                    )
                    .child(crate::controls::secondary_button("VS Code", || {
                        crate::workbench::apply_keymap(open_deveco_core::KeymapSettings {
                            preset: open_deveco_core::KeymapPreset::VsCode,
                            ..Default::default()
                        });
                    })),
            )
    }

    fn toolbar(os: Os, width: f32) -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ToolbarHarness>());
        config.environment.os = os;
        config.viewport = Size::new(px(width), px(610.));
        Headless::start(config).expect("responsive toolbar")
    }

    #[test]
    fn overflow_keeps_hidden_actions_reachable_on_all_desktops() -> Result<(), String> {
        for os in [Os::MacOs, Os::Windows, Os::Linux] {
            let mut app = toolbar(os, 1160.);
            app.wait_for("id:workbench.everywhere")?;
            assert!(app.screen().layout("id:toolbar.overflow")?.is_none());
            assert_eq!(app.screen().layout("主菜单")?.is_some(), os != Os::MacOs);
            for width in [730., 840., 490., 1160., 490.] {
                app.set_viewport(Size::new(px(width), px(610.)))?;
                let header = app.screen().layout("id:workspace-toolbar")?.unwrap().bounds;
                let usable = header.size.width.0
                    - if os == Os::MacOs {
                        0.
                    } else {
                        MENU_BUTTON_WIDTH
                    };
                let compact = usable < BUILD_WIDTH;
                let overflow = usable < FULL_WIDTH;
                for id in [
                    "toolbar.project",
                    "toolbar.device",
                    "toolbar.run",
                    "toolbar.debug",
                ] {
                    let button = app.screen().layout(&format!("id:{id}"))?.unwrap();
                    assert!(
                        !button.clipped && button.bounds.right() <= px(width),
                        "{os:?} {id} at {width}"
                    );
                }
                if !compact {
                    app.press("id:toolbar.build")?;
                    app.wait_for("id:toolbar.sync")?;
                    app.press_key("escape")?;
                }
                assert_eq!(
                    app.screen().layout("id:workbench.everywhere")?.is_some(),
                    !overflow
                );
                if !overflow {
                    continue;
                }
                app.press("id:toolbar.overflow")?;
                for label in ["项目结构", "随处搜索", "IDE 和项目设置"] {
                    app.wait_for(label)?;
                }
                if compact {
                    for label in [
                        "版本控制",
                        "同步",
                        "构建",
                        "运行/调试配置",
                        "性能分析",
                        "选择产品和目标",
                        "检查",
                    ] {
                        app.wait_for(label)?;
                    }
                }
                app.press_key("escape")?;
            }
            app.press("id:toolbar.overflow")?;
            app.press("IDE 和项目设置")?;
            app.wait_for("运行任何内容…")?;
            app.press("设置…")?;
            app.wait_for("settings opened")?;
        }
        Ok(())
    }

    #[test]
    fn expanding_system_menus_never_displaces_the_toolbar() -> Result<(), String> {
        for os in [Os::Windows, Os::Linux] {
            let mut app = toolbar(os, 1100.);
            app.wait_for("主菜单")?;
            for width in [1100., 1200., 1300., 1440., 1600., 1970., 1300.] {
                app.set_viewport(Size::new(px(width), px(610.)))?;
                for id in [
                    "toolbar.vcs",
                    "toolbar.build",
                    "toolbar.run_config",
                    "toolbar.device",
                    "toolbar.run",
                    "toolbar.debug",
                    "toolbar.config-more",
                    "select-product",
                    "workbench.everywhere",
                ] {
                    let layout = app
                        .screen()
                        .layout(&format!("id:{id}"))?
                        .ok_or_else(|| format!("{os:?} missing {id} at {width}"))?;
                    assert!(
                        !layout.clipped && layout.bounds.right() <= px(width),
                        "{os:?} clipped {id} at {width}"
                    );
                }
                if width == 1970. {
                    app.wait_for("文件")?;
                }
            }
            app.wait_for("主菜单")?;
        }
        Ok(())
    }

    #[test]
    fn analysis_remains_available_while_build_commands_are_disabled() -> Result<(), String> {
        let mut app = toolbar(Os::MacOs, 1140.);
        app.wait_for("Sync")?;
        for job in ["Sync", "Run", "Test", "Build"] {
            app.press(job)?;
            app.press(if job == "Build" {
                "id:toolbar.build.progress"
            } else {
                "id:toolbar.build"
            })?;
            app.wait_for("构建分析器")?;
            assert!(!app.screen().enabled("清理工程")?);
            assert!(!app.screen().enabled("重新构建工程")?);
            assert!(app.screen().enabled("分析 HAP/APP…")?);
            app.press("构建分析器")?;
            app.wait_for("analysis opened")?;
        }
        Ok(())
    }

    #[test]
    fn build_module_shortcut_tracks_the_live_keymap() -> Result<(), String> {
        let mut app = toolbar(Os::Linux, 1120.);
        app.wait_for("id:toolbar.build")?;
        app.press("id:toolbar.build")?;
        app.wait_for("Ctrl+F9")?;
        app.press_key("escape")?;
        app.press("VS Code")?;
        app.press("id:toolbar.build")?;
        app.wait_for("Ctrl+Shift+B")?;
        assert!(!app.screen().texts().contains(&"Ctrl+F9"));
        Ok(())
    }

    #[test]
    fn compact_toolbar_keeps_build_and_product_choices() -> Result<(), String> {
        let mut app = toolbar(Os::MacOs, 515.);
        app.wait_for("id:toolbar.overflow")?;
        app.press("id:toolbar.overflow")?;
        app.press("构建")?;
        app.wait_for("清理工程")?;
        app.wait_for("构建分析器")?;
        app.press_key("escape")?;
        app.press("选择产品和目标")?;
        app.wait_for("编辑配置…")?;
        app.wait_for("重新构建工程")?;
        Ok(())
    }

    #[test]
    fn profile_action_opens_profiler_from_main_toolbar() -> Result<(), String> {
        let mut app = toolbar(Os::Linux, 1120.);
        app.wait_for("id:toolbar.config-more")?;
        app.press("id:toolbar.config-more")?;
        app.wait_for("id:toolbar.profile")?;
        app.wait_for("id:toolbar.lint")?;
        assert!(!app.screen().enabled("id:toolbar.apply-code")?);
        assert!(!app.screen().enabled("id:toolbar.apply-restart")?);
        app.press("id:toolbar.profile")?;
        app.wait_for("profiler opened")?;
        Ok(())
    }

    #[derive(Default)]
    struct MockAttachEnv {
        devices: std::sync::Mutex<Vec<open_deveco_core::DeviceInfo>>,
        started: std::sync::Mutex<Vec<open_deveco_core::DebugSessionConfig>>,
    }

    impl open_deveco_core::DeviceService for MockAttachEnv {
        fn name(&self) -> &'static str {
            "mock-attach-toolbar-device"
        }
        fn list_devices(&self) -> open_deveco_core::CoreResult<Vec<open_deveco_core::DeviceInfo>> {
            Ok(self.devices.lock().unwrap().clone())
        }
        fn list_processes(
            &self,
            id: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::DeviceProcessInfo>> {
            assert_eq!(id, "target-1");
            Ok(vec![
                open_deveco_core::DeviceProcessInfo {
                    pid: 101,
                    bundle_name: "com.opendeveco.sample".into(),
                    user: "app".into(),
                },
                open_deveco_core::DeviceProcessInfo {
                    pid: 202,
                    bundle_name: "org.unrelated.other".into(),
                    user: "other".into(),
                },
            ])
        }
        fn install_package(
            &self,
            _: &str,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            panic!("Attach must not install")
        }
    }

    impl open_deveco_core::DapService for MockAttachEnv {
        fn name(&self) -> &'static str {
            "mock-attach-toolbar-dap"
        }
        fn start_session(
            &self,
            cfg: open_deveco_core::DebugSessionConfig,
        ) -> open_deveco_core::CoreResult<open_deveco_core::DebugSessionHandle> {
            self.started.lock().unwrap().push(cfg);
            Ok(open_deveco_core::DebugSessionHandle {
                session_id: "attach-s1".into(),
            })
        }
        fn stop_session(
            &self,
            _: &open_deveco_core::DebugSessionHandle,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
    }

    struct RestoreAttachServices(open_deveco_core::AppServices);
    impl Drop for RestoreAttachServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[component]
    fn AttachToolbarHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        store::simulate(None, None);
        store::open_here(vec![std::path::PathBuf::from("/samples/attach-toolbar")]);
        let mut overrides = std::collections::BTreeMap::new();
        overrides.insert("attach.menu".to_string(), "ctrl+alt+f5".to_string());
        let mut preset_map = std::collections::BTreeMap::new();
        preset_map.insert(open_deveco_core::KeymapPreset::DevEco, overrides);
        crate::workbench::apply_keymap(open_deveco_core::KeymapSettings {
            overrides: preset_map,
            ..Default::default()
        });
        crate::workbench::bind(false);
        view()
            .child(menu_bar_row())
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(crate::controls::secondary_button(
                        "Refresh Targets",
                        store::refresh_devices,
                    ))
                    .child(crate::controls::secondary_button("Simulate Build", || {
                        store::simulate(
                            Some(Activity::Build(open_deveco_core::BuildTask::Build)),
                            None,
                        );
                    }))
                    .child(crate::controls::secondary_button("Simulate Debug", || {
                        store::simulate(None, Some(open_deveco_core::DebugSessionStatus::Running));
                    }))
                    .child(crate::controls::secondary_button("Clear Sim", || {
                        store::simulate(None, None);
                    }))
                    .child(crate::controls::secondary_button(
                        "Invoke Command",
                        crate::windows::attach::open,
                    )),
            )
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(text(|| format!("status={}", store::status_message())))
                    .child(text(|| format!("debug_active={}", store::debug_active())))
                    .child(text(attach_reason))
                    .child(text(|| {
                        let base = crate::controls::action_hint("attach.menu")();
                        format!("ready={}", attach_hint() == base)
                    })),
            )
            .child(crate::windows::attach::window())
    }

    fn install_attach_env(online: bool) -> (std::sync::Arc<MockAttachEnv>, RestoreAttachServices) {
        let env = std::sync::Arc::new(MockAttachEnv::default());
        if online {
            env.devices
                .lock()
                .unwrap()
                .push(open_deveco_core::DeviceInfo {
                    id: "target-1".into(),
                    name: "Phone".into(),
                    state: open_deveco_core::DeviceState::Online,
                    is_emulator: false,
                });
        }
        let mut services = crate::services::app_services();
        let restore = RestoreAttachServices(services.clone());
        services.device = env.clone();
        services.dap = env.clone();
        crate::services::set_app_services(services);
        (env, restore)
    }

    #[test]
    fn attach_between_debug_and_more_opens_project_processes_and_cancels() -> Result<(), String> {
        use nsh_core::platform::ColorScheme;

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let (env, _restore) = install_attach_env(true);
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<AttachToolbarHarness>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1160.), px(760.));
            let mut app = Headless::start(config).expect("attach toolbar harness");
            let gone = std::time::Duration::from_secs(1);

            app.wait_for("id:toolbar.config-more")?;
            app.wait_for("id:attach.menu")?;
            app.press("Refresh Targets")?;
            app.wait_for("ready=true")?;

            let debug = app.screen().layout("id:toolbar.debug")?.unwrap();
            let more = app.screen().layout("id:toolbar.config-more")?.unwrap();
            let attach = app.screen().layout("id:attach.menu")?.unwrap();
            let variant = app.screen().layout("id:select-product")?.unwrap();
            assert!(!attach.clipped);
            assert!(debug.bounds.right() <= attach.bounds.origin.x);
            assert!(attach.bounds.right() <= more.bounds.origin.x);
            assert!(more.bounds.right() <= variant.bounds.origin.x);
            assert!(app.screen().enabled("id:attach.menu")?);

            let idle_bg = app
                .screen()
                .view_style("id:attach.menu")?
                .unwrap()
                .background_color;
            app.hover("id:attach.menu")?;
            let hover_bg = app
                .screen()
                .view_style("id:attach.menu")?
                .unwrap()
                .background_color;
            assert_ne!(idle_bg, hover_bg);
            app.hover("Refresh Targets")?;

            // Clicking standalone button opens current project's filtered processes; Cancel starts no session.
            app.press("id:attach.menu")?;
            app.wait_for("id:attach.table")?;
            app.wait_for("id:attach.pid-101")?;
            app.wait_for_gone("id:attach.pid-202", gone)?;
            app.press("id:attach.cancel")?;
            app.wait_for_gone("id:attach.table", gone)?;
            assert!(env.started.lock().unwrap().is_empty());
            app.wait_for("debug_active=false")?;

            // Keyboard command opens Attach dialog and Escape cancels without starting a session.
            app.press_key("ctrl+alt+f5")?;
            app.wait_for("id:attach.pid-101")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:attach.table", gone)?;
            assert!(env.started.lock().unwrap().is_empty());
            app.wait_for("debug_active=false")?;

            app.press("Clear Sim")?;
            app.wait_for("debug_active=false")?;
        }
        Ok(())
    }

    #[test]
    fn attach_toolbar_states_report_missing_target_active_session_and_compact_access()
    -> Result<(), String> {
        let (env, _restore) = install_attach_env(false);
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<AttachToolbarHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(760.));
        let mut app = Headless::start(config).expect("attach state harness");
        let gone = std::time::Duration::from_secs(1);

        // No connected target -> explicit status on toolbar & inside Attach dialog.
        app.wait_for("id:attach.menu")?;
        app.press("Refresh Targets")?;
        app.wait_for("No HDC device connected")?;
        assert!(app.screen().enabled("id:attach.menu")?);
        app.press("id:attach.menu")?;
        app.wait_for("id:attach.status")?;
        assert!(!app.screen().enabled("id:attach.go")?);
        app.press_key("escape")?;
        app.wait_for_gone("id:attach.table", gone)?;

        // Compact layout still keeps Attach Debugger reachable inside overflow menu with clear status.
        app.set_viewport(Size::new(px(490.), px(760.)))?;
        app.wait_for("id:toolbar.overflow")?;
        app.press("id:toolbar.overflow")?;
        app.wait_for("id:attach.menu")?;
        app.wait_for("No HDC device connected")?;
        assert!(app.screen().enabled("id:attach.menu")?);
        app.press("id:attach.menu")?;
        app.wait_for("id:attach.status")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:attach.table", gone)?;

        // Active build and active debug session disable Attach Debugger and expose explicit reasons.
        app.set_viewport(Size::new(px(1160.), px(760.)))?;
        app.wait_for("id:attach.menu")?;
        app.press("Simulate Debug")?;
        app.wait_for("Stop the active debug session first")?;
        assert!(!app.screen().enabled("id:attach.menu")?);
        app.press("Invoke Command")?;
        app.wait_for("status=Stop the active debug session first")?;
        assert!(app.screen().layout("id:attach.table")?.is_none());

        app.set_viewport(Size::new(px(490.), px(760.)))?;
        app.wait_for("id:toolbar.overflow")?;
        app.press("id:toolbar.overflow")?;
        app.wait_for("id:attach.menu")?;
        assert!(!app.screen().enabled("id:attach.menu")?);
        app.press_key("escape")?;

        app.press("Simulate Build")?;
        app.wait_for("Building…")?;
        app.set_viewport(Size::new(px(1160.), px(760.)))?;
        app.wait_for("id:attach.menu")?;
        assert!(!app.screen().enabled("id:attach.menu")?);
        app.press("Clear Sim")?;
        app.wait_for("No HDC device connected")?;
        assert!(app.screen().enabled("id:attach.menu")?);
        assert!(env.started.lock().unwrap().is_empty());
        app.wait_for("debug_active=false")?;
        Ok(())
    }

    struct RestoreConfigMoreServices(open_deveco_core::AppServices);
    impl Drop for RestoreConfigMoreServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    struct MockConfigMoreProject {
        saves: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    fn config_more_test_project(root: &std::path::Path) -> open_deveco_core::ProjectInfo {
        open_deveco_core::ProjectInfo {
            name: "more-demo".into(),
            root: root.to_path_buf(),
            bundle_name: Some("com.example.more".into()),
            modules: vec![open_deveco_core::ModuleInfo {
                name: "entry".into(),
                kind: open_deveco_core::ModuleKind::Entry,
                root: root.join("entry"),
                targets: vec![open_deveco_core::ModuleTargetInfo {
                    name: "default".into(),
                    apply_to_products: Vec::new(),
                }],
                abilities: vec!["EntryAbility".into()],
                device_types: Vec::new(),
            }],
            products: vec![open_deveco_core::ProductInfo {
                name: "default".into(),
                ..Default::default()
            }],
            build_modes: Vec::new(),
            arkui_x: None,
        }
    }

    impl open_deveco_core::ProjectService for MockConfigMoreProject {
        fn name(&self) -> &'static str {
            "mock-config-more-project"
        }
        fn detect_project(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            Ok(config_more_test_project(root))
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
            _: &open_deveco_core::RunConfigurations,
        ) -> open_deveco_core::CoreResult<()> {
            self.saves
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }
    }

    fn seed_two_more_configs() {
        let root = std::env::temp_dir().join("open-deveco-test-config-more");
        profiles::seed_profiles_for_test(
            config_more_test_project(&root),
            open_deveco_core::RunConfigurations {
                items: vec![
                    open_deveco_core::RunConfiguration {
                        name: "HarmonyApp".into(),
                        module_name: "entry".into(),
                        product_name: "default".into(),
                        ability_name: "EntryAbility".into(),
                        ..Default::default()
                    },
                    open_deveco_core::RunConfiguration {
                        name: "SecondConfig".into(),
                        module_name: "entry".into(),
                        product_name: "default".into(),
                        ability_name: "EntryAbility".into(),
                        ..Default::default()
                    },
                ],
                active: 0,
            },
        );
    }

    #[component]
    fn ConfigMoreHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::store::seed_plugin_editor();
        store::simulate(None, None);
        seed_two_more_configs();
        view()
            .w_full()
            .flex_col()
            .child(menu_bar_row())
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(crate::controls::secondary_button("Simulate Run", || {
                        store::simulate(Some(Activity::Run), None);
                    }))
                    .child(crate::controls::secondary_button("Clear Sim", || {
                        store::simulate(None, None);
                    }))
                    .child(crate::controls::secondary_button("Reset Configs", || {
                        seed_two_more_configs();
                    }))
                    .child(crate::controls::secondary_button("Seed Empty", || {
                        let root = std::env::temp_dir().join("open-deveco-test-config-more");
                        profiles::seed_profiles_for_test(
                            config_more_test_project(&root),
                            open_deveco_core::RunConfigurations {
                                items: Vec::new(),
                                active: 0,
                            },
                        );
                    })),
            )
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(text(|| format!("active={}", profiles::active_name())))
                    .child(text(|| format!("count={}", profiles::summaries().len()))),
            )
            .child(crate::windows::configurations::window())
            .child(crate::windows::configurations::delete_dialog())
    }

    #[test]
    fn config_more_menu_edits_and_deletes_active_configuration_across_themes_and_layouts()
    -> Result<(), String> {
        use nsh_core::platform::ColorScheme;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        let gone = std::time::Duration::from_secs(1);
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let saves = Arc::new(AtomicUsize::new(0));
            let mut services = crate::services::app_services();
            let _restore = RestoreConfigMoreServices(services.clone());
            services.project = Arc::new(MockConfigMoreProject {
                saves: saves.clone(),
            });
            crate::services::set_app_services(services);

            let mut config = EngineConfig::new(nsh_testing::windowed_root::<ConfigMoreHarness>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1240.), px(760.));
            let mut app = Headless::start(config).expect("config more harness");

            app.wait_for("id:toolbar.config-more")?;
            app.wait_for("active=HarmonyApp")?;
            app.wait_for("count=2")?;

            let debug = app.screen().layout("id:toolbar.debug")?.unwrap();
            let more = app.screen().layout("id:toolbar.config-more")?.unwrap();
            assert!(!more.clipped);
            assert!(debug.bounds.right() <= more.bounds.origin.x);

            let idle_bg = app
                .screen()
                .view_style("id:toolbar.config-more")?
                .unwrap()
                .background_color;
            app.hover("id:toolbar.config-more")?;
            let hover_bg = app
                .screen()
                .view_style("id:toolbar.config-more")?
                .unwrap()
                .background_color;
            assert_ne!(idle_bg, hover_bg);
            app.hover("Clear Sim")?;

            // Open More Actions popup -> Escape closes cleanly without mutating state.
            app.press("id:toolbar.config-more")?;
            app.wait_for("Configuration")?;
            app.wait_for("id:toolbar.config-more.edit")?;
            app.wait_for("id:toolbar.config-more.delete")?;
            assert!(!app.screen().shows("Pin"));
            assert!(!app.screen().shows("Unpin"));
            app.press_key("escape")?;
            app.wait_for_gone("id:toolbar.config-more.edit", gone)?;

            // Switch active config to SecondConfig -> More Actions header and keyboard Edit target follow.
            app.press("id:toolbar.run_config")?;
            app.wait_for("SecondConfig")?;
            app.press("SecondConfig")?;
            app.wait_for("active=SecondConfig")?;
            let base_saves = saves.load(Ordering::Relaxed);

            app.press("id:toolbar.config-more")?;
            app.wait_for("id:toolbar.config-more.edit")?;
            assert!(app.screen().texts().contains(&"SecondConfig"));
            assert!(app.screen().enabled("id:toolbar.config-more.edit")?);
            assert!(app.screen().enabled("id:toolbar.config-more.delete")?);
            app.press_key("down")?;
            app.press_key("return")?;
            app.wait_for("id:configuration-name")?;
            assert_eq!(
                app.screen().input_text("id:configuration-name")?,
                Some("SecondConfig")
            );
            app.press("Cancel")?;
            app.wait_for_gone("id:configuration-name", gone)?;
            assert_eq!(saves.load(Ordering::Relaxed), base_saves);
            app.wait_for("active=SecondConfig")?;

            // Busy execution disables Delete with clear reason while Edit remains enabled.
            app.press("Simulate Run")?;
            app.press("id:toolbar.config-more")?;
            app.wait_for("id:toolbar.config-more.delete")?;
            assert!(app.screen().enabled("id:toolbar.config-more.edit")?);
            assert!(!app.screen().enabled("id:toolbar.config-more.delete")?);
            app.wait_for("Stop the running task or debug session before deleting.")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:toolbar.config-more.delete", gone)?;
            app.press("Clear Sim")?;

            // Delete confirmation dialog supports cancel (Escape & Cancel button) and confirmed delete.
            app.press("id:toolbar.config-more")?;
            app.wait_for("id:toolbar.config-more.delete")?;
            app.press("id:toolbar.config-more.delete")?;
            app.wait_for("id:run-config-delete-dialog")?;
            app.wait_for("Delete run configuration “SecondConfig”?")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:run-config-delete-dialog", gone)?;
            assert_eq!(saves.load(Ordering::Relaxed), base_saves);
            app.wait_for("count=2")?;

            app.press("id:toolbar.config-more")?;
            app.wait_for("id:toolbar.config-more.delete")?;
            app.press("id:toolbar.config-more.delete")?;
            app.wait_for("id:run-config.cancel-delete")?;
            app.press("id:run-config.cancel-delete")?;
            app.wait_for_gone("id:run-config-delete-dialog", gone)?;
            assert_eq!(saves.load(Ordering::Relaxed), base_saves);

            app.press("id:toolbar.config-more")?;
            app.wait_for("id:toolbar.config-more.delete")?;
            app.press("id:toolbar.config-more.delete")?;
            app.wait_for("id:run-config.confirm-delete")?;
            app.press("id:run-config.confirm-delete")?;
            app.wait_for_gone("id:run-config-delete-dialog", gone)?;
            assert_eq!(saves.load(Ordering::Relaxed), base_saves + 1);
            app.wait_for("count=1")?;
            app.wait_for("active=HarmonyApp")?;

            // Last remaining configuration cannot be deleted.
            app.press("id:toolbar.config-more")?;
            app.wait_for("id:toolbar.config-more.delete")?;
            assert!(app.screen().enabled("id:toolbar.config-more.edit")?);
            assert!(!app.screen().enabled("id:toolbar.config-more.delete")?);
            app.wait_for("Keep at least one run configuration.")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:toolbar.config-more.delete", gone)?;

            // Compact / narrow toolbar mirrors Edit… and confirmed Delete cleanly.
            app.press("Reset Configs")?;
            app.wait_for("count=2")?;
            app.press("id:toolbar.run_config")?;
            app.wait_for("SecondConfig")?;
            app.press("SecondConfig")?;
            app.wait_for("active=SecondConfig")?;
            let compact_base_saves = saves.load(Ordering::Relaxed);

            app.set_viewport(Size::new(px(490.), px(760.)))?;
            app.wait_for("id:toolbar.overflow")?;
            app.press("id:toolbar.overflow")?;
            app.wait_for("Run/Debug Configurations")?;
            app.press("Run/Debug Configurations")?;
            app.wait_for("id:toolbar.overflow.config-edit")?;
            app.wait_for("id:toolbar.overflow.config-delete")?;
            assert!(app.screen().texts().contains(&"SecondConfig"));
            app.press("id:toolbar.overflow.config-edit")?;
            app.wait_for("id:configuration-name")?;
            assert_eq!(
                app.screen().input_text("id:configuration-name")?,
                Some("SecondConfig")
            );
            app.press("Cancel")?;
            app.wait_for_gone("id:configuration-name", gone)?;
            assert_eq!(saves.load(Ordering::Relaxed), compact_base_saves);

            app.press("id:toolbar.overflow")?;
            app.wait_for("Run/Debug Configurations")?;
            app.press("Run/Debug Configurations")?;
            app.wait_for("id:toolbar.overflow.config-delete")?;
            app.press("id:toolbar.overflow.config-delete")?;
            app.wait_for("id:run-config.confirm-delete")?;
            app.press("id:run-config.confirm-delete")?;
            app.wait_for_gone("id:run-config-delete-dialog", gone)?;
            assert_eq!(saves.load(Ordering::Relaxed), compact_base_saves + 1);
            app.wait_for("count=1")?;
            app.wait_for("active=HarmonyApp")?;

            // Empty configuration list keeps Edit… and Delete safely disabled.
            app.set_viewport(Size::new(px(1240.), px(760.)))?;
            app.wait_for("id:toolbar.config-more")?;
            app.press("Seed Empty")?;
            app.wait_for("count=0")?;
            app.wait_for("id:toolbar.run_config >> Add Configuration")?;
            assert!(!app.screen().enabled("id:toolbar.run")?);
            assert!(!app.screen().enabled("id:toolbar.debug")?);
            app.press("id:toolbar.config-more")?;
            app.wait_for("id:toolbar.config-more.edit")?;
            assert!(!app.screen().enabled("id:toolbar.config-more.edit")?);
            assert!(!app.screen().enabled("id:toolbar.config-more.delete")?);
            app.press_key("escape")?;
        }
        Ok(())
    }

    #[test]
    fn account_entry_positions_between_structure_and_everywhere_and_mirrors_overflow()
    -> Result<(), String> {
        for os in [Os::MacOs, Os::Windows, Os::Linux] {
            let mut app = toolbar(os, 1160.);
            app.wait_for("id:signing.structure")?;
            app.wait_for("id:toolbar.account")?;
            app.wait_for("id:workbench.everywhere")?;

            let structure = app.screen().layout("id:signing.structure")?.unwrap();
            let account = app.screen().layout("id:toolbar.account")?.unwrap();
            let everywhere = app.screen().layout("id:workbench.everywhere")?.unwrap();
            for item in [structure, account, everywhere] {
                assert!(!item.clipped, "{os:?} utility button clipped");
                assert!(item.bounds.right() <= px(1160.));
            }
            assert!(structure.bounds.right() <= account.bounds.origin.x);
            assert!(account.bounds.right() <= everywhere.bounds.origin.x);

            app.set_viewport(Size::new(px(490.), px(610.)))?;
            app.wait_for("id:toolbar.overflow")?;
            assert!(app.screen().layout("id:toolbar.account")?.is_none());

            app.press("id:toolbar.overflow")?;
            app.wait_for("text:/项目账号/")?;
            app.press("text:/项目账号/")?;
            app.wait_for("id:toolbar.overflow.account.configure")?;
            app.wait_for("id:toolbar.overflow.account.open_cloud")?;
            app.press_key("escape")?;
            app.press_key("escape")?;
        }
        Ok(())
    }

    #[test]
    fn account_entry_distinguishes_all_states_and_keeps_session_on_cancel_across_themes()
    -> Result<(), String> {
        use open_deveco_core::{
            BuildArtifact, BuildService, BuildTarget, CoreError, CoreResult, SignatureVerification,
            SigningConfig, SigningProvider, SigningSettings,
            cloud::{
                AgcAdapter, AgcUpdate, ApmProvider, App, AppDistributionProvider, CloudProvider,
                CloudRuntime, CredentialStore, Fault, Inspector, Invocation, Metric, Resource,
            },
        };
        use std::sync::{
            Arc, Mutex,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        };

        struct ControlledCloud {
            active_adapter: Mutex<Option<std::path::PathBuf>>,
            account_name: Mutex<Option<String>>,
            fail_account: AtomicBool,
            fail_sign_in: AtomicBool,
            sign_in_calls: AtomicUsize,
            sign_out_calls: AtomicUsize,
        }

        impl ControlledCloud {
            fn new() -> Self {
                Self {
                    active_adapter: Mutex::new(None),
                    account_name: Mutex::new(None),
                    fail_account: AtomicBool::new(false),
                    fail_sign_in: AtomicBool::new(false),
                    sign_in_calls: AtomicUsize::new(0),
                    sign_out_calls: AtomicUsize::new(0),
                }
            }
        }

        impl AgcAdapter for ControlledCloud {
            fn validate(&self, value: &str, _: &std::path::Path) -> CoreResult<()> {
                if value.is_empty() || value.ends_with("alpha") {
                    Ok(())
                } else {
                    Err(CoreError::InvalidInput("invalid adapter".into()))
                }
            }
            fn prepare(&self, value: &str, _: &std::path::Path) -> CoreResult<AgcUpdate<'_>> {
                let path = (!value.is_empty()).then(|| std::path::PathBuf::from(value));
                Ok(AgcUpdate {
                    path: path.clone(),
                    apply: Box::new(move || *self.active_adapter.lock().unwrap() = path),
                })
            }
            fn active_path(&self) -> Option<std::path::PathBuf> {
                self.active_adapter.lock().unwrap().clone()
            }
        }

        impl CloudRuntime for ControlledCloud {
            fn invoke(
                &self,
                _: &Invocation,
                _: Arc<AtomicBool>,
                _: &mut dyn FnMut(Inspector) -> CoreResult<()>,
            ) -> CoreResult<String> {
                Ok("ok".into())
            }
            fn provider(&self) -> Option<&dyn open_deveco_core::cloud::Agc> {
                self.active_adapter
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map(|_| self as &dyn open_deveco_core::cloud::Agc)
            }
        }

        impl CredentialStore for ControlledCloud {
            fn account(&self, _: &AtomicBool) -> CoreResult<Option<String>> {
                if self.fail_account.load(Ordering::Acquire) {
                    return Err(CoreError::ProcessFailed("token expired".into()));
                }
                Ok(self.account_name.lock().unwrap().clone())
            }
            fn sign_in(&self, _: &AtomicBool) -> CoreResult<String> {
                if self.fail_sign_in.load(Ordering::Acquire) {
                    return Err(CoreError::ProcessFailed("invalid credentials".into()));
                }
                self.sign_in_calls.fetch_add(1, Ordering::AcqRel);
                let acct = "dev@harmony.example".to_owned();
                *self.account_name.lock().unwrap() = Some(acct.clone());
                Ok(acct)
            }
            fn sign_out(&self, _: &AtomicBool) -> CoreResult<()> {
                self.sign_out_calls.fetch_add(1, Ordering::AcqRel);
                *self.account_name.lock().unwrap() = None;
                Ok(())
            }
        }

        impl CloudProvider for ControlledCloud {
            fn projects(&self, _: &AtomicBool) -> CoreResult<Vec<App>> {
                Ok(vec![App {
                    id: "sample".into(),
                    name: "Demo".into(),
                    bundle: "org.demo".into(),
                }])
            }
            fn deploy(
                &self,
                _: &App,
                _: &std::path::Path,
                _: &Resource,
                _: &AtomicBool,
            ) -> CoreResult<()> {
                Ok(())
            }
            fn sync_schema(&self, _: &App, _: &std::path::Path, _: &AtomicBool) -> CoreResult<()> {
                Ok(())
            }
        }

        impl ApmProvider for ControlledCloud {
            fn faults(&self, _: &App, _: u16, _: &AtomicBool) -> CoreResult<Vec<Fault>> {
                Ok(Vec::new())
            }
            fn metrics(&self, _: &App, _: u16, _: &AtomicBool) -> CoreResult<Vec<Metric>> {
                Ok(Vec::new())
            }
            fn upload_mapping(
                &self,
                _: &App,
                _: &std::path::Path,
                _: &AtomicBool,
            ) -> CoreResult<()> {
                Ok(())
            }
        }

        impl AppDistributionProvider for ControlledCloud {
            fn upload(
                &self,
                _: &str,
                _: &std::path::Path,
                _: &AtomicBool,
                _: &mut dyn FnMut(u8),
            ) -> CoreResult<()> {
                Ok(())
            }
            fn review_status(&self, _: &App, _: &AtomicBool) -> CoreResult<String> {
                Ok("ok".into())
            }
        }

        impl SigningProvider for ControlledCloud {
            fn settings(&self, _: &std::path::Path) -> CoreResult<SigningSettings> {
                unreachable!()
            }
            fn save(
                &self,
                _: &std::path::Path,
                _: &SigningSettings,
            ) -> CoreResult<SigningSettings> {
                unreachable!()
            }
            fn generate_key_and_csr(&self, _: &open_deveco_core::KeyRequest) -> CoreResult<()> {
                unreachable!()
            }
            fn generate_debug(&self, _: &str, _: &str) -> CoreResult<SigningConfig> {
                unreachable!()
            }
            fn certificate(
                &self,
                _: &std::path::Path,
            ) -> CoreResult<open_deveco_core::CertificateInfo> {
                unreachable!()
            }
            fn verify(&self, _: &std::path::Path) -> CoreResult<SignatureVerification> {
                unreachable!()
            }
        }

        impl BuildService for ControlledCloud {
            fn name(&self) -> &'static str {
                "controlled-cloud"
            }
            fn build(
                &self,
                _: &std::path::Path,
                _: BuildTarget,
                _: bool,
            ) -> CoreResult<BuildArtifact> {
                unreachable!()
            }
            fn sync_project(&self, _: &std::path::Path) -> CoreResult<()> {
                unreachable!()
            }
            fn agc_adapter(&self) -> Option<&dyn AgcAdapter> {
                Some(self)
            }
            fn cloud_runtime(&self) -> Option<&dyn CloudRuntime> {
                Some(self)
            }
        }

        struct RestoreBuild(open_deveco_core::AppServices);
        impl Drop for RestoreBuild {
            fn drop(&mut self) {
                crate::services::set_app_services(self.0.clone());
            }
        }

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let backend = Arc::new(ControlledCloud::new());
            let mut services = crate::services::test_services();
            let _restore = RestoreBuild(crate::services::app_services());
            services.build = backend.clone();
            crate::services::set_app_services(services);

            #[component]
            fn AccountToolbarHarness() -> impl IntoElement {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                crate::store::seed_plugin_editor();
                crate::workbench::apply_keymap(Default::default());
                let _timer = nsh_core::element::set_interval(
                    std::time::Duration::from_millis(20),
                    store::poll_runtime_streams,
                );
                view()
                    .size_full()
                    .flex_col()
                    .child(menu_bar_row())
                    .child(text(|| {
                        format!("acct={:?}", store::cloud::account_status())
                    }))
                    .child(
                        view()
                            .flex_row()
                            .gap_1()
                            .child(crate::controls::secondary_button(
                                "Configure Provider",
                                || {
                                    let adapter_path =
                                        std::env::temp_dir().join("open-deveco-test-agc-alpha");
                                    let path_str = adapter_path.to_string_lossy().into_owned();
                                    store::cloud::seed_adapter_for_test(&path_str, &path_str);
                                },
                            ))
                            .child(crate::controls::secondary_button(
                                "Simulate Invalid Adapter",
                                || {
                                    store::cloud::seed_adapter_for_test("", "/nonexistent/agc");
                                },
                            ))
                            .child(crate::controls::secondary_button(
                                "Outside Click Target",
                                || {},
                            )),
                    )
                    .child(crate::windows::settings_window())
                    .child(when(
                        || store::active_left_tab() == LeftToolTab::Cloud,
                        crate::panels::cloud::sidebar,
                    ))
            }

            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<AccountToolbarHarness>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1240.), px(760.));
            let mut app = Headless::start(config).expect("account toolbar harness");
            let gone = Duration::from_secs(1);

            app.wait_for("id:toolbar.account")?;
            app.wait_for("id:toolbar.account.status")?;
            app.wait_for("acct=Unconfigured")?;
            let unconfigured_bg = app
                .screen()
                .view_style("id:toolbar.account.status")?
                .unwrap()
                .background_color;

            // 1. Unconfigured -> tooltip + popover points straight to Build / AGC settings.
            app.hover("id:toolbar.account")?;
            app.wait_for("Project Account: Not configured")?;
            app.press("id:toolbar.account")?;
            app.wait_for("id:toolbar.account.popover")?;
            app.wait_for("id:toolbar.account.configure")?;
            app.press("id:toolbar.account.configure")?;
            app.wait_for_gone("id:toolbar.account.popover", gone)?;
            app.wait_for("id:agc.path")?;
            app.press("Cancel")?;
            app.wait_for_gone("id:agc.path", gone)?;

            // 2. Disconnected -> distinct status badge, endpoint visible, Sign In connects cleanly.
            app.press("Configure Provider")?;
            app.wait_for("text:/acct=Disconnected/")?;
            let disconnected_bg = app
                .screen()
                .view_style("id:toolbar.account.status")?
                .unwrap()
                .background_color;
            assert_ne!(disconnected_bg, unconfigured_bg);

            app.press("id:toolbar.account")?;
            app.wait_for("Not signed in")?;
            app.wait_for("id:toolbar.account.endpoint")?;
            app.press("id:toolbar.account.connect")?;
            app.wait_for_gone("id:toolbar.account.popover", gone)?;

            app.wait_for("text:/acct=Connected .*dev@harmony\\.example/")?;
            let connected_bg = app
                .screen()
                .view_style("id:toolbar.account.status")?
                .unwrap()
                .background_color;
            assert_ne!(connected_bg, unconfigured_bg);
            assert_ne!(connected_bg, disconnected_bg);

            // 3. Connected -> keyboard focus entry (Tab -> Down), Tab/Down nav, Esc cancel keeps session & restores trigger focus.
            // Move hover off toolbar triggers before sampling idle background so Tab focus change is isolated.
            app.hover("Outside Click Target")?;
            let account_unfocused_bg = app
                .screen()
                .view_style("id:toolbar.account")?
                .unwrap()
                .background_color;
            let mut focused_trigger = false;
            for _ in 0..40 {
                app.press_key("tab")?;
                if app
                    .screen()
                    .view_style("id:toolbar.account")?
                    .is_some_and(|s| s.background_color != account_unfocused_bg)
                {
                    focused_trigger = true;
                    break;
                }
            }
            assert!(focused_trigger, "expected Tab to focus id:toolbar.account");
            app.press_key("down")?;
            app.wait_for("id:toolbar.account.popover")?;
            app.wait_for("id:toolbar.account.identity")?;
            app.wait_for("dev@harmony.example")?;
            app.press_key("down")?;
            app.press_key("tab")?;
            app.press_key("up")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:toolbar.account.popover", gone)?;
            assert_eq!(backend.sign_out_calls.load(Ordering::Acquire), 0);
            app.wait_for("text:/acct=Connected .*dev@harmony\\.example/")?;

            // Focus returned to id:toolbar.account after Esc -> Return re-opens popover, click outside preserves session.
            app.press_key("return")?;
            app.wait_for("id:toolbar.account.popover")?;
            app.press("Outside Click Target")?;
            app.wait_for_gone("id:toolbar.account.popover", gone)?;
            assert_eq!(backend.sign_out_calls.load(Ordering::Acquire), 0);
            app.wait_for("text:/acct=Connected .*dev@harmony\\.example/")?;

            // Open CloudDev account panel from Connected menu.
            app.press("id:toolbar.account")?;
            app.wait_for("id:toolbar.account.open_cloud")?;
            app.press("id:toolbar.account.open_cloud")?;
            app.wait_for("id:cloud.explorer")?;

            // 4. Expired / Failed -> check connection fails -> warning/error state + distinct badge + Reconnect recovers.
            backend.fail_account.store(true, Ordering::Release);
            app.press("id:toolbar.account")?;
            app.wait_for("id:toolbar.account.refresh")?;
            app.press("id:toolbar.account.refresh")?;
            app.wait_for_gone("id:toolbar.account.popover", gone)?;
            app.wait_for("id:cloud.account-error")?;
            app.wait_for("text:/acct=ExpiredOrFailed/")?;
            let expired_bg = app
                .screen()
                .view_style("id:toolbar.account.status")?
                .unwrap()
                .background_color;
            assert_ne!(expired_bg, unconfigured_bg);
            assert_ne!(expired_bg, disconnected_bg);
            assert_ne!(expired_bg, connected_bg);

            app.press("id:toolbar.account")?;
            app.wait_for("Session expired or invalid")?;
            app.wait_for("process failed: token expired")?;
            app.wait_for("Reconnect to AGC")?;

            // Simulate provider session having actually expired (`provider.account() == None`) while UI holds
            // `ExpiredOrFailed { account: Some(..), .. }`, verifying one-click Reconnect invokes `sign_in`.
            backend.fail_account.store(false, Ordering::Release);
            *backend.account_name.lock().unwrap() = None;
            let sign_ins_before = backend.sign_in_calls.load(Ordering::Acquire);
            app.press("id:toolbar.account.connect")?;
            app.wait_for_gone("id:toolbar.account.popover", gone)?;
            app.wait_for_gone("id:cloud.account-error", gone)?;
            app.wait_for("text:/acct=Connected .*dev@harmony\\.example/")?;
            assert_eq!(
                backend.sign_in_calls.load(Ordering::Acquire),
                sign_ins_before + 1
            );
            app.press("id:toolbar.account")?;
            app.wait_for("id:toolbar.account.sign_out")?;
            app.press("id:toolbar.account.sign_out")?;
            app.wait_for_gone("id:toolbar.account.popover", gone)?;
            app.wait_for("id:cloud.connect")?;
            app.wait_for("text:/acct=Disconnected/")?;

            app.press("Simulate Invalid Adapter")?;
            app.wait_for("text:/acct=ExpiredOrFailed/")?;
            app.press("id:toolbar.account")?;
            app.wait_for("Session expired or invalid")?;
            app.wait_for("id:toolbar.account.configure")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:toolbar.account.popover", gone)?;
        }
        Ok(())
    }

    #[test]
    fn settings_gear_opens_run_anything_first_and_runs_only_on_confirmation_across_themes()
    -> Result<(), String> {
        use nsh_core::platform::ColorScheme;
        use open_deveco_core::{
            BuildArtifact, BuildReport, BuildRequest, BuildService, BuildTarget, CoreResult,
            HvigorTask, OhpmOperation, RunConfiguration, RunConfigurationKind, RunConfigurations,
        };
        use std::sync::{Arc, Mutex};

        #[derive(Default)]
        struct RunAnythingBuildMock {
            hvigor_tasks: Mutex<Vec<String>>,
            ohpm_ops: Mutex<Vec<String>>,
            builds: Mutex<Vec<String>>,
            syncs: std::sync::atomic::AtomicUsize,
        }

        impl BuildService for RunAnythingBuildMock {
            fn name(&self) -> &'static str {
                "run-anything-mock"
            }
            fn build(
                &self,
                _: &std::path::Path,
                _: BuildTarget,
                _: bool,
            ) -> CoreResult<BuildArtifact> {
                unreachable!()
            }
            fn run_build(&self, req: &BuildRequest) -> CoreResult<BuildReport> {
                self.builds
                    .lock()
                    .unwrap()
                    .push(format!("{:?}:{}", req.task, req.module_name));
                Ok(BuildReport {
                    success: true,
                    ..Default::default()
                })
            }
            fn run_hvigor_task(
                &self,
                req: &BuildRequest,
                task: &HvigorTask,
            ) -> CoreResult<BuildReport> {
                let target = match &task.module {
                    Some((m, _)) => format!("{m}:{}", task.name),
                    None => task.name.clone(),
                };
                self.hvigor_tasks
                    .lock()
                    .unwrap()
                    .push(format!("{}|{target}", req.workspace_root.display()));
                Ok(BuildReport {
                    success: true,
                    ..Default::default()
                })
            }
            fn run_ohpm_with_proxy(
                &self,
                dir: &std::path::Path,
                op: &OhpmOperation,
                _: Option<&str>,
                _: Option<&str>,
            ) -> CoreResult<BuildReport> {
                self.ohpm_ops
                    .lock()
                    .unwrap()
                    .push(format!("{}|{op:?}", dir.display()));
                Ok(BuildReport {
                    success: true,
                    ..Default::default()
                })
            }
            fn sync_project(&self, _: &std::path::Path) -> CoreResult<()> {
                self.syncs.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                Ok(())
            }
            fn run_sync_for(&self, _: &BuildRequest) -> CoreResult<BuildReport> {
                self.syncs.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                Ok(BuildReport {
                    success: true,
                    ..Default::default()
                })
            }
        }

        struct RestoreServices(open_deveco_core::AppServices);
        impl Drop for RestoreServices {
            fn drop(&mut self) {
                crate::services::set_app_services(self.0.clone());
            }
        }

        #[component]
        fn RunAnythingHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            store::seed_plugin_editor();
            let root = std::env::temp_dir().join("open-deveco-test-run-anything");
            let mut project = config_more_test_project(&root);
            project.name = "RunAnythingApp".into();
            profiles::seed_profiles_for_test(
                project,
                RunConfigurations {
                    items: vec![
                        RunConfiguration {
                            name: "HarmonyApp".into(),
                            module_name: "entry".into(),
                            product_name: "default".into(),
                            ability_name: "EntryAbility".into(),
                            ..Default::default()
                        },
                        RunConfiguration {
                            name: "BuildAppTask".into(),
                            kind: RunConfigurationKind::HvigorTask,
                            module_name: "entry".into(),
                            product_name: "default".into(),
                            hvigor_task: "hvigorw assembleApp".into(),
                            pinned: true,
                            ..Default::default()
                        },
                    ],
                    active: 0,
                },
            );
            let _poll = nsh_core::element::set_interval(
                std::time::Duration::from_millis(250),
                store::poll_runtime_streams,
            );
            view()
                .size_full()
                .flex_col()
                .child(menu_bar_row())
                .child(
                    view()
                        .flex_row()
                        .gap_1()
                        .child(text(|| format!("active={}", profiles::active_name())))
                        .child(when(store::show_settings_modal, || text("settings opened")))
                        .child(crate::controls::secondary_button(
                            "Close Settings",
                            store::close_settings_modal,
                        ))
                        .child(crate::controls::secondary_button("Idle Reset", || {
                            store::simulate(None, None);
                        }))
                        .child(crate::controls::secondary_button("Close Project", || {
                            store::back_to_welcome();
                        })),
                )
                .child(when(
                    crate::modals::run_anything::is_open,
                    crate::modals::run_anything::dialog,
                ))
        }

        let step_wait = |app: &mut Headless, label: &str, sel: &str| -> Result<(), String> {
            app.wait_for(sel)
                .map_err(|e| format!("{label} ({sel}): {e}"))
        };
        let wait_bg =
            |app: &mut Headless, what: &str, check: &dyn Fn() -> bool| -> Result<(), String> {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while !check() {
                    if std::time::Instant::now() >= deadline {
                        return Err(format!("{what} never happened in 5000 ms"));
                    }
                    let _ = app.next_change(std::time::Duration::from_millis(20));
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Ok(())
            };
        let gone = std::time::Duration::from_secs(2);
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let build = Arc::new(RunAnythingBuildMock::default());
            let saves = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let mut services = crate::services::test_services();
            let _restore = RestoreServices(crate::services::app_services());
            services.build = build.clone();
            services.project = Arc::new(MockConfigMoreProject {
                saves: saves.clone(),
            });
            crate::services::set_app_services(services);

            let mut config = EngineConfig::new(nsh_testing::windowed_root::<RunAnythingHarness>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1240.), px(760.));
            let mut app = Headless::start(config).expect("run anything harness");

            step_wait(&mut app, "init", "id:menu.settings")?;
            let everywhere = app.screen().layout("id:workbench.everywhere")?.unwrap();
            let gear = app.screen().layout("id:menu.settings")?.unwrap();
            assert!(!gear.clipped);
            assert!(everywhere.bounds.right() <= gear.bounds.origin.x);

            // 1. Wide toolbar gear menu puts Run Anything… first above Settings…, and Settings… stays reachable.
            app.press("id:menu.settings")?;
            step_wait(&mut app, "step1", "id:toolbar.settings.run_anything")?;
            step_wait(&mut app, "step1", "id:toolbar.settings.preferences")?;
            let run_anything_layout = app
                .screen()
                .layout("id:toolbar.settings.run_anything")?
                .unwrap();
            let prefs_layout = app
                .screen()
                .layout("id:toolbar.settings.preferences")?
                .unwrap();
            assert!(run_anything_layout.bounds.origin.y < prefs_layout.bounds.origin.y);
            app.press("id:toolbar.settings.preferences")?;
            step_wait(&mut app, "step1", "settings opened")?;
            app.press("Close Settings")?;
            app.wait_for_gone("settings opened", gone)?;

            // 2. Narrow overflow exposes the IDE and Project Settings submenu -> Run Anything…
            app.set_viewport(Size::new(px(490.), px(760.)))?;
            step_wait(&mut app, "step2", "id:toolbar.overflow")?;
            app.press("id:toolbar.overflow")?;
            step_wait(&mut app, "step2", "IDE and Project Settings")?;
            app.press("IDE and Project Settings")?;
            step_wait(&mut app, "step2", "id:toolbar.overflow.run_anything")?;
            step_wait(&mut app, "step2", "id:toolbar.overflow.settings")?;
            app.press("id:toolbar.overflow.run_anything")?;
            step_wait(&mut app, "step2", "id:run-anything-modal")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:run-anything-modal", gone)?;

            // 3. Keyboard entry via wide gear button: Tab -> menu.settings -> Return -> Run Anything…
            app.set_viewport(Size::new(px(1240.), px(760.)))?;
            step_wait(&mut app, "step3", "id:menu.settings")?;
            app.hover("Idle Reset")?;
            let gear_idle_bg = app
                .screen()
                .view_style("id:menu.settings")?
                .unwrap()
                .background_color;
            assert_eq!(gear_idle_bg, None);
            let mut focused_gear = false;
            for _ in 0..45 {
                app.press_key("tab")?;
                if app
                    .screen()
                    .view_style("id:menu.settings")?
                    .is_some_and(|s| s.background_color != gear_idle_bg)
                {
                    focused_gear = true;
                    break;
                }
            }
            assert!(focused_gear, "expected Tab to focus id:menu.settings");
            app.press_key("return")?;
            step_wait(&mut app, "step3", "id:toolbar.settings.run_anything")?;
            app.press_key("return")?;
            step_wait(&mut app, "step3", "id:run-anything-modal")?;
            step_wait(&mut app, "step3", "id:run-anything-query")?;

            // 4. Prioritization: active + pinned configs appear before tasks; typing & Up/Down never run anything.
            step_wait(&mut app, "step4", "id:run-anything-row-0")?;
            assert!(
                app.screen()
                    .accessibility_state("id:run-anything-row-0")?
                    .selected
            );
            assert!(
                app.screen()
                    .texts()
                    .iter()
                    .any(|t| *t == "HarmonyApp" || *t == "BuildAppTask")
            );
            app.press_key("down")?;
            assert!(
                app.screen()
                    .accessibility_state("id:run-anything-row-1")?
                    .selected
            );
            app.press_key("up")?;
            assert!(
                app.screen()
                    .accessibility_state("id:run-anything-row-0")?
                    .selected
            );
            app.type_text("id:run-anything-query", "clean")?;
            app.wait_for_gone("id:run-anything-row-0 >> text:HarmonyApp", gone)?;
            step_wait(&mut app, "step4", "id:run-anything-row-0")?;
            assert!(build.hvigor_tasks.lock().unwrap().is_empty());
            assert!(build.builds.lock().unwrap().is_empty());
            assert!(build.ohpm_ops.lock().unwrap().is_empty());
            assert_eq!(build.syncs.load(std::sync::atomic::Ordering::Acquire), 0);

            // 5. Escape restores focus to id:menu.settings without running anything; backdrop click also cancels cleanly.
            app.press_key("escape")?;
            app.wait_for_gone("id:run-anything-modal", gone)?;
            assert!(build.hvigor_tasks.lock().unwrap().is_empty());
            assert!(build.builds.lock().unwrap().is_empty());
            app.press_key("return")?;
            step_wait(&mut app, "step5", "id:toolbar.settings.run_anything")?;
            app.press("id:toolbar.settings.run_anything")?;
            step_wait(&mut app, "step5", "id:run-anything-backdrop")?;
            app.press_at(
                "id:run-anything-backdrop",
                nsh_core::geometry::point(px(12.), px(12.)),
            )?;
            app.wait_for_gone("id:run-anything-modal", gone)?;
            assert!(build.hvigor_tasks.lock().unwrap().is_empty());

            // 6. Unmatched query renders empty state, Enter keeps modal open with error feedback.
            app.press("id:menu.settings")?;
            step_wait(&mut app, "step6", "id:toolbar.settings.run_anything")?;
            app.press("id:toolbar.settings.run_anything")?;
            step_wait(&mut app, "step6", "id:run-anything-query")?;
            app.type_text("id:run-anything-query", "zzz-unsupported-cmd")?;
            step_wait(&mut app, "step6", "id:run-anything-empty")?;
            app.press_key("return")?;
            step_wait(&mut app, "step6", "id:run-anything-error")?;
            assert!(app.screen().layout("id:run-anything-modal")?.is_some());

            // 7. Typed hvigorw command runs only after confirmation against the current project.
            app.clear("id:run-anything-query")?;
            app.type_text("id:run-anything-query", "hvigorw :entry:assembleHap")?;
            step_wait(
                &mut app,
                "step7",
                "id:run-anything-row-0 >> text:hvigorw :entry:assembleHap",
            )?;
            assert!(build.hvigor_tasks.lock().unwrap().is_empty());
            app.press_key("return")?;
            app.wait_for_gone("id:run-anything-modal", gone)?;
            wait_bg(&mut app, "hvigor task recorded", &|| {
                !build.hvigor_tasks.lock().unwrap().is_empty()
            })?;
            assert!(
                build
                    .hvigor_tasks
                    .lock()
                    .unwrap()
                    .last()
                    .unwrap()
                    .contains("entry:assembleHap")
            );
            app.press("Idle Reset")?;

            // 8. Typed ohpm install runs against current project cleanly.
            app.press("id:menu.settings")?;
            step_wait(&mut app, "step8", "id:toolbar.settings.run_anything")?;
            app.press("id:toolbar.settings.run_anything")?;
            step_wait(&mut app, "step8", "id:run-anything-query")?;
            app.type_text("id:run-anything-query", "ohpm install")?;
            step_wait(
                &mut app,
                "step8",
                "id:run-anything-row-0 >> text:Install OHPM Dependencies (ohpm install)",
            )?;
            app.press_key("return")?;
            app.wait_for_gone("id:run-anything-modal", gone)?;
            wait_bg(&mut app, "ohpm install recorded", &|| {
                !build.ohpm_ops.lock().unwrap().is_empty()
            })?;
            app.press("Idle Reset")?;

            // 9. Confirming a Run Configuration activates & executes it cleanly.
            app.press("id:menu.settings")?;
            step_wait(&mut app, "step9", "id:toolbar.settings.run_anything")?;
            app.press("id:toolbar.settings.run_anything")?;
            step_wait(&mut app, "step9", "id:run-anything-query")?;
            app.type_text("id:run-anything-query", "BuildAppTask")?;
            step_wait(
                &mut app,
                "step9",
                "id:run-anything-row-0 >> text:BuildAppTask",
            )?;
            let hv_count = build.hvigor_tasks.lock().unwrap().len();
            app.press_key("return")?;
            app.wait_for_gone("id:run-anything-modal", gone)?;
            step_wait(&mut app, "step9", "active=BuildAppTask")?;
            wait_bg(&mut app, "run config hvigor task ran", &|| {
                build.hvigor_tasks.lock().unwrap().len() > hv_count
            })?;
            app.press("Idle Reset")?;

            // 10. Closed project shows explicit warning & surfaces error on Enter without execution.
            let prev_hv = build.hvigor_tasks.lock().unwrap().len();
            app.press("Close Project")?;
            app.press("id:menu.settings")?;
            step_wait(&mut app, "step10", "id:toolbar.settings.run_anything")?;
            app.press("id:toolbar.settings.run_anything")?;
            step_wait(&mut app, "step10", "id:run-anything-no-project")?;
            app.type_text("id:run-anything-query", "hvigorw clean")?;
            app.press_key("return")?;
            step_wait(&mut app, "step10", "id:run-anything-error")?;
            assert_eq!(build.hvigor_tasks.lock().unwrap().len(), prev_hv);
            app.press_key("escape")?;
            app.wait_for_gone("id:run-anything-modal", gone)?;
        }
        Ok(())
    }

    #[test]
    fn settings_gear_menu_opens_plugins_page_preserving_drafts() -> Result<(), String> {
        #[component]
        fn GearPluginsHarness() -> impl IntoElement {
            untracked(|| {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                crate::plugins::initialize();
            });
            view()
                .size_full()
                .flex_col()
                .child(settings_menu())
                .child(text(|| format!("page={:?}", store::settings_page())))
                .child(text(|| format!("dirty={}", store::settings_changed())))
                .child(
                    nsh_base::button()
                        .test_id("edit-draft")
                        .on_press(|| {
                            store::open_preferences();
                            store::edit_pref(|p| p.interface.red_green = !p.interface.red_green);
                        })
                        .child(text("Edit Draft")),
                )
        }

        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<GearPluginsHarness>(),
        ))
        .unwrap();
        app.wait_for("id:menu.settings")?;
        app.press("id:edit-draft")?;
        app.wait_for("text:dirty=true")?;
        app.press("id:menu.settings")?;
        app.wait_for("id:toolbar.settings.plugins")?;
        app.press("id:toolbar.settings.plugins")?;
        app.wait_for("text:page=Plugins")?;
        app.wait_for("text:dirty=true")?;
        Ok(())
    }

    #[test]
    fn settings_gear_menu_switches_theme_and_cancel_preserves_saved() -> Result<(), String> {
        #[component]
        fn GearThemeHarness() -> impl IntoElement {
            untracked(|| {
                crate::projects::test_scope();
                crate::theme::initialize();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                crate::plugins::initialize();
            });
            view()
                .size_full()
                .flex_col()
                .child(settings_menu())
                .child(text(|| format!("mode={:?}", crate::theme::saved().mode)))
                .child(
                    nsh_base::button()
                        .test_id("seed-light")
                        .on_press(|| {
                            let prefs = open_deveco_core::ThemeSettings {
                                mode: open_deveco_core::ThemeMode::Light,
                                ..crate::theme::saved()
                            };
                            let _ = crate::theme::persist(Some(prefs), None);
                        })
                        .child(text("Seed Light")),
                )
        }

        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<GearThemeHarness>(),
        ))
        .unwrap();
        let gone = std::time::Duration::from_secs(2);
        app.wait_for("id:menu.settings")?;
        app.press("id:seed-light")?;
        app.wait_for("text:mode=Light")?;

        // Open gear menu and Theme submenu, then cancel with Escape.
        app.press("id:menu.settings")?;
        app.wait_for("id:toolbar.settings.theme")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:toolbar.settings.theme", gone)?;
        app.wait_for("text:mode=Light")?;

        // Open gear menu, open Theme submenu, switch to Dark.
        app.press("id:menu.settings")?;
        app.wait_for("id:toolbar.settings.theme")?;
        app.press("id:toolbar.settings.theme")?;
        app.wait_for("id:toolbar.settings.theme.dark")?;
        app.press("id:toolbar.settings.theme.dark")?;
        app.wait_for("text:mode=Dark")?;

        // Switch to HighContrast.
        app.press("id:menu.settings")?;
        app.wait_for("id:toolbar.settings.theme")?;
        app.press("id:toolbar.settings.theme")?;
        app.wait_for("id:toolbar.settings.theme.contrast")?;
        app.press("id:toolbar.settings.theme.contrast")?;
        app.wait_for("text:mode=HighContrast")?;

        // Switch back to Light.
        app.press("id:menu.settings")?;
        app.wait_for("id:toolbar.settings.theme")?;
        app.press("id:toolbar.settings.theme")?;
        app.wait_for("id:toolbar.settings.theme.light")?;
        app.press("id:toolbar.settings.theme.light")?;
        app.wait_for("text:mode=Light")?;
        Ok(())
    }

    #[test]
    fn settings_gear_menu_switches_keymap_and_opens_editor() -> Result<(), String> {
        struct ServicesGuard(open_deveco_core::AppServices);
        impl Drop for ServicesGuard {
            fn drop(&mut self) {
                crate::services::set_app_services(self.0.clone());
            }
        }
        struct MockKeymapProject(
            std::sync::Arc<std::sync::Mutex<open_deveco_core::KeymapSettings>>,
        );
        impl open_deveco_core::ProjectService for MockKeymapProject {
            fn name(&self) -> &'static str {
                "mock-keymap-project"
            }
            fn detect_project(
                &self,
                root: &std::path::Path,
            ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
                Ok(config_more_test_project(root))
            }
            fn list_recent_projects(
                &self,
            ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>>
            {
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
            fn read_project_file(
                &self,
                _: &std::path::Path,
            ) -> open_deveco_core::CoreResult<String> {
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
            fn load_keymap(
                &self,
            ) -> open_deveco_core::CoreResult<open_deveco_core::KeymapSettings> {
                Ok(self.0.lock().unwrap().clone())
            }
            fn save_keymap(
                &self,
                settings: &open_deveco_core::KeymapSettings,
            ) -> open_deveco_core::CoreResult<()> {
                *self.0.lock().unwrap() = settings.clone();
                Ok(())
            }
        }

        let prev = crate::services::app_services();
        let _guard = ServicesGuard(prev.clone());
        let saved = std::sync::Arc::new(std::sync::Mutex::new(
            open_deveco_core::KeymapSettings::default(),
        ));
        let mut services = prev;
        services.project = std::sync::Arc::new(MockKeymapProject(saved.clone()));
        crate::services::set_app_services(services);

        #[component]
        fn GearKeymapHarness() -> impl IntoElement {
            untracked(|| {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                crate::plugins::initialize();
            });
            view()
                .size_full()
                .flex_col()
                .child(settings_menu())
                .child(text(|| {
                    format!("preset={:?}", crate::workbench::settings().preset)
                }))
                .child(text(|| {
                    let prefs = crate::workbench::settings();
                    let custom = prefs
                        .overrides
                        .get(&open_deveco_core::KeymapPreset::DevEco)
                        .and_then(|map| map.get("workbench.left"))
                        .cloned()
                        .unwrap_or_default();
                    format!("custom={custom}")
                }))
                .child(text(|| format!("page={:?}", store::settings_page())))
                .child(
                    nsh_base::button()
                        .test_id("seed-keymap")
                        .on_press(|| {
                            let mut prefs = open_deveco_core::KeymapSettings::default();
                            prefs
                                .overrides
                                .entry(open_deveco_core::KeymapPreset::DevEco)
                                .or_default()
                                .insert("workbench.left".into(), "Alt+9".into());
                            let _ = crate::services::app_services().project.save_keymap(&prefs);
                            crate::workbench::apply_keymap(prefs);
                        })
                        .child(text("Seed Keymap")),
                )
        }

        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<GearKeymapHarness>(),
        ))
        .unwrap();
        let gone = std::time::Duration::from_secs(2);
        app.wait_for("id:menu.settings")?;
        app.press("id:seed-keymap")?;
        app.wait_for("text:preset=DevEco")?;
        app.wait_for("text:custom=Alt+9")?;

        // Open gear menu and cancel with Escape -> preset and custom binding preserved.
        app.press("id:menu.settings")?;
        app.wait_for("id:toolbar.settings.keymap")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:toolbar.settings.keymap", gone)?;
        app.wait_for("text:preset=DevEco")?;
        app.wait_for("text:custom=Alt+9")?;

        // Switch to VsCode.
        app.press("id:menu.settings")?;
        app.wait_for("id:toolbar.settings.keymap")?;
        app.press("id:toolbar.settings.keymap")?;
        app.wait_for("id:toolbar.settings.keymap.vscode")?;
        app.press("id:toolbar.settings.keymap.vscode")?;
        app.wait_for("text:preset=VsCode")?;
        app.wait_for("text:custom=Alt+9")?;
        assert_eq!(
            saved.lock().unwrap().preset,
            open_deveco_core::KeymapPreset::VsCode
        );

        // Switch back to DevEco -> custom override preserved.
        app.press("id:menu.settings")?;
        app.wait_for("id:toolbar.settings.keymap")?;
        app.press("id:toolbar.settings.keymap")?;
        app.wait_for("id:toolbar.settings.keymap.deveco")?;
        app.press("id:toolbar.settings.keymap.deveco")?;
        app.wait_for("text:preset=DevEco")?;
        app.wait_for("text:custom=Alt+9")?;
        assert_eq!(
            saved.lock().unwrap().preset,
            open_deveco_core::KeymapPreset::DevEco
        );

        // Open full Keymap editor.
        app.press("id:menu.settings")?;
        app.wait_for("id:toolbar.settings.keymap")?;
        app.press("id:toolbar.settings.keymap")?;
        app.wait_for("id:toolbar.settings.keymap.open")?;
        app.press("id:toolbar.settings.keymap.open")?;
        app.wait_for("text:page=Keymap")?;
        Ok(())
    }

    #[test]
    fn settings_gear_menu_syncs_view_mode_with_system_menu() -> Result<(), String> {
        #[component]
        fn GearViewModeHarness() -> impl IntoElement {
            untracked(|| {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                crate::plugins::initialize();
            });
            view()
                .size_full()
                .flex_col()
                .child(settings_menu())
                .child(text(|| {
                    format!(
                        "presentation={} distraction={}",
                        store::presentation_mode_active(),
                        store::distraction_free()
                    )
                }))
                .child(text(|| {
                    format!(
                        "toolbar={} bars={} status={}",
                        store::toolbar_visible(),
                        store::tool_window_bars_visible(),
                        store::status_bar_visible()
                    )
                }))
                .child(
                    nsh_base::button()
                        .test_id("system-toggle-presentation")
                        .on_press(store::toggle_presentation_mode)
                        .child(text("System Presentation")),
                )
        }

        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<GearViewModeHarness>(),
        ))
        .unwrap();
        let gone = std::time::Duration::from_secs(2);
        app.wait_for("id:menu.settings")?;
        app.wait_for("text:presentation=false distraction=false")?;

        // Open gear menu and cancel with Escape -> unchanged.
        app.press("id:menu.settings")?;
        app.wait_for("id:toolbar.settings.view_mode")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:toolbar.settings.view_mode", gone)?;
        app.wait_for("text:presentation=false distraction=false")?;

        // Toggle Distraction Free Mode on and back off -> restores layout.
        app.press("id:menu.settings")?;
        app.wait_for("id:toolbar.settings.view_mode")?;
        app.press("id:toolbar.settings.view_mode")?;
        app.wait_for("id:toolbar.settings.view_mode.distraction_free")?;
        app.press("id:toolbar.settings.view_mode.distraction_free")?;
        app.wait_for("text:presentation=false distraction=true")?;

        app.press("id:menu.settings")?;
        app.wait_for("id:toolbar.settings.view_mode")?;
        app.press("id:toolbar.settings.view_mode")?;
        app.wait_for("id:toolbar.settings.view_mode.distraction_free")?;
        app.press("id:toolbar.settings.view_mode.distraction_free")?;
        app.wait_for("text:presentation=false distraction=false")?;

        // Toggle Presentation Mode via system menu path -> gear menu reflects active state.
        app.press("id:system-toggle-presentation")?;
        app.wait_for("text:presentation=true distraction=false")?;
        app.press("id:menu.settings")?;
        app.wait_for("id:toolbar.settings.view_mode")?;
        app.press("id:toolbar.settings.view_mode")?;
        app.wait_for("id:toolbar.settings.view_mode.presentation_mode")?;
        app.press("id:toolbar.settings.view_mode.presentation_mode")?;
        app.wait_for("text:presentation=false distraction=false")?;
        Ok(())
    }
}
