//! Responsive project, device and execution controls in the native title bar.
use super::*;

const BUILD_WIDTH: f32 = 640.;
const FULL_WIDTH: f32 = 920.;
const MENU_BUTTON_WIDTH: f32 = 30.;

type Action = (Lucide, &'static str, fn());
const UTILITIES: [Action; 3] = [
    (
        Lucide::FolderCog,
        "signing.structure",
        crate::windows::signing::open_structure,
    ),
    (
        Lucide::Search,
        "workbench.everywhere",
        crate::plugins::open_everywhere,
    ),
    (Lucide::Settings, "menu.settings", store::open_preferences),
];

pub(super) fn menu_bar_row() -> impl IntoElement {
    // Measure the content after NSH reserves the native window controls.
    let available = signal(0.);
    let mac = nsh_core::element::apple_keys();
    let plugin_width = signal(0.);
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
        if available.get() - plugin_width.get() >= FULL_WIDTH + width {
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
    // Reserve space for pause/resume, stop and rerun while debugging.
    let compact = computed(move || {
        room.get()
            < BUILD_WIDTH
                + if store::debug_active() {
                    3. * MENU_BUTTON_WIDTH
                } else {
                    0.
                }
    });
    crate::controls::viewport::title_bar(40.)
        .bg(|| theme().sidebar)
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            view()
                .test_id("workspace-toolbar")
                .on_layout(move |bounds: &Bounds<Points>| available.set(bounds.size.width.0))
                .flex_1()
                .min_w(px(0.))
                .px_2()
                .flex_row()
                .items_center()
                .gap_1()
                .child(when(
                    move || !mac,
                    move || {
                        view().flex_shrink_0().child(
                            when(
                                move || menu_width.get() > MENU_BUTTON_WIDTH,
                                move || {
                                    view()
                                        .on_layout(move |bounds: &Bounds<Points>| {
                                            measured_menu.set(Some((
                                                store::ui_language(),
                                                bounds.size.width.0,
                                            )))
                                        })
                                        .child(expanded_menu())
                                },
                            )
                            .otherwise(|| main_menu(Lucide::Menu)),
                        )
                    },
                ))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(project_menu(room))
                        .child(when(
                            move || !compact.get(),
                            move || {
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_0p5()
                                    .child(crate::plugins::vcs::branch_menu(room))
                                    .child(when(
                                        || store::git_branch().is_some(),
                                        vcs_quick_actions,
                                    ))
                            },
                        )),
                )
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
                                .child(device_menu(
                                    move || px((room.get() - 265.).clamp(60., 190.)),
                                ))
                                .child(run_actions())
                        },
                    )
                    .otherwise(move || run_toolbar(room)),
                )
                .child(
                    when(
                        move || room.get() >= FULL_WIDTH,
                        || {
                            view()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(separator())
                                .children(
                                    UTILITIES
                                        .map(|(icon, key, run)| toolbar_action(icon, key, run)),
                                )
                        },
                    )
                    .otherwise(move || overflow(compact, plugins)),
                ),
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
        .children(UTILITIES.map(|(icon, key, run)| command_menu_action(Some(icon), key, run)))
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
        .child(
            command_menu_action(
                Some(Lucide::RotateCw),
                "debugger.apply_code",
                store::apply_changes,
            )
            .disabled(|| !store::can_reload()),
        )
        .child(
            command_menu_action(
                Some(Lucide::RefreshCw),
                "debugger.apply_restart",
                store::apply_changes_and_restart,
            )
            .disabled(|| !store::can_reload()),
        )
        .child(attach_menu_action())
        .child(command_menu_action(
            Some(Lucide::Gauge),
            "toolbar.profile",
            store::trigger_profiler,
        ))
        .child(context_submenu(
            Some(Lucide::Layers),
            tr("run_config.product_menu"),
            variant_items(),
        ))
        .child(command_menu_action(
            Some(Lucide::ShieldCheck),
            "toolbar.lint",
            store::trigger_lint,
        ))
        .child(menu_divider())
}

fn run_toolbar(available: Memo<f32>) -> impl IntoElement {
    view()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap_0p5()
        .child(task_action(
            Lucide::RefreshCw,
            "toolbar.sync",
            store::trigger_sync,
            |job| matches!(job, Some(Activity::Sync | Activity::Packages)),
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
        .child(separator())
        .child(module_config_menu())
        .child(device_menu(move || {
            px(((available.get() - 800.) * 0.50 + 144.).clamp(120., 420.))
        }))
        .child(run_actions())
        .child(config_more_menu())
        .child(toolbar_action(
            Lucide::Gauge,
            "toolbar.profile",
            store::trigger_profiler,
        ))
        .child(apply_menu())
        .child(attach_action())
        .child(variant_menu())
        .child(toolbar_action(
            Lucide::ShieldCheck,
            "toolbar.lint",
            store::trigger_lint,
        ))
}

fn vcs_quick_actions() -> impl IntoElement {
    view()
        .test_id("toolbar.vcs-actions")
        .flex_row()
        .items_center()
        .gap_0p5()
        .child(
            toolbar_action(
                Lucide::ArrowDownToLine,
                "toolbar.vcs_update",
                crate::plugins::vcs::workflows::pull,
            )
            .disabled(crate::plugins::vcs::writing),
        )
        .child(toolbar_action(
            Lucide::GitCommitHorizontal,
            "toolbar.vcs_commit",
            crate::plugins::vcs::open,
        ))
        .child(
            toolbar_action(
                Lucide::ArrowUpFromLine,
                "toolbar.vcs_push",
                crate::plugins::vcs::workflows::push,
            )
            .disabled(crate::plugins::vcs::writing),
        )
}

fn apply_menu() -> impl IntoElement {
    popup_menu()
        .trigger(
            view()
                .test_id("toolbar.apply-menu")
                .accessible(true)
                .focusable(true)
                .disabled(|| !store::can_reload())
                .disabled_style(|s| s.opacity(0.45))
                .cursor_pointer()
                .h(px(28.))
                .px_1p5()
                .gap_0p5()
                .flex_row()
                .items_center()
                .rounded(|| theme().radius)
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(tr("debugger.apply")))
                .child(lucide_icon(Lucide::RotateCw, 15.5, || {
                    color(theme().sidebar_foreground)
                }))
                .child(lucide_icon(Lucide::ChevronDown, 10., || {
                    color(theme().muted_foreground)
                })),
        )
        .child(
            command_menu_action(
                Some(Lucide::RotateCw),
                "debugger.apply_code",
                store::apply_changes,
            )
            .test_id("toolbar.apply-code")
            .disabled(|| !store::can_reload()),
        )
        .child(
            command_menu_action(
                Some(Lucide::RefreshCw),
                "debugger.apply_restart",
                store::apply_changes_and_restart,
            )
            .test_id("toolbar.apply-restart")
            .disabled(|| !store::can_reload()),
        )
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

pub(super) fn config_menu_pin_action(
    id: impl Into<SharedString>,
    pinned: bool,
    on_select: impl Fn() + 'static,
) -> nsh_base::MenuItemElement {
    let id: SharedString = id.into();
    let (icon, label) = if pinned {
        (Lucide::PinOff, "run_config.unpin")
    } else {
        (Lucide::Pin, "run_config.pin")
    };
    crate::controls::icon_menu_action(Some(icon), tr(label), None, on_select).test_id(id.as_ref())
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
                .w(px(28.))
                .h(px(28.))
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
                .h(px(30.))
                .px_1p5()
                .flex_row()
                .items_center()
                .gap_0p5()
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
                .child(lucide_icon(Lucide::ChevronDown, 10., || {
                    color(theme().muted_foreground)
                })),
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
                .h(px(28.))
                .px_1p5()
                .gap_1()
                .flex_row()
                .items_center()
                .rounded(|| theme().radius)
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(profiles::summary))
                .child(lucide_icon(Lucide::Layers, 16., || {
                    color(theme().sidebar_foreground)
                }))
                .child(lucide_icon(Lucide::ChevronDown, 11., || {
                    color(theme().muted_foreground)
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
            for width in [840., 490., 1160., 490.] {
                app.set_viewport(Size::new(px(width), px(610.)))?;
                let compact = width < BUILD_WIDTH;
                let overflow = width < FULL_WIDTH;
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
                assert_eq!(app.screen().layout("id:toolbar.sync")?.is_some(), !compact);
                assert_eq!(
                    app.screen().layout("id:workbench.everywhere")?.is_some(),
                    !overflow
                );
                if !overflow {
                    continue;
                }
                app.press("id:toolbar.overflow")?;
                for label in ["项目结构", "随处搜索", "设置…"] {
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
                    "toolbar.profile",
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
        app.wait_for("id:toolbar.profile")?;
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
    fn standalone_attach_button_sits_after_apply_opens_project_processes_and_cancels()
    -> Result<(), String> {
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

            app.wait_for("id:toolbar.apply-menu")?;
            app.wait_for("id:attach.menu")?;
            app.press("Refresh Targets")?;
            app.wait_for("ready=true")?;

            let apply = app.screen().layout("id:toolbar.apply-menu")?.unwrap();
            let attach = app.screen().layout("id:attach.menu")?.unwrap();
            let variant = app.screen().layout("id:select-product")?.unwrap();
            assert!(!attach.clipped);
            assert!(apply.bounds.right() <= attach.bounds.origin.x);
            assert!(attach.bounds.right() <= variant.bounds.origin.x);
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
            app.press("id:toolbar.config-more")?;
            app.wait_for("id:toolbar.config-more.edit")?;
            assert!(!app.screen().enabled("id:toolbar.config-more.edit")?);
            assert!(!app.screen().enabled("id:toolbar.config-more.delete")?);
            app.press_key("escape")?;
        }
        Ok(())
    }
}
