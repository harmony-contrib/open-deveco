//! Responsive project, device and execution controls in the native title bar.
use super::*;

const BUILD_WIDTH: f32 = 640.;
const FULL_WIDTH: f32 = 920.;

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
    let menu_width = signal(0.);
    let plugin_width = signal(0.);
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
    let compact = computed(move || room.get() < BUILD_WIDTH);
    let expanded = move || {
        let menu_width = if store::ui_language() == LanguageOption::Ru {
            1420.
        } else {
            1200.
        };
        available.get() >= menu_width
    };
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
                        view()
                            .flex_shrink_0()
                            .on_layout(move |bounds: &Bounds<Points>| {
                                menu_width.set(bounds.size.width.0)
                            })
                            .child(
                                when(expanded, expanded_menu).otherwise(|| main_menu(Lucide::Menu)),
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
                            move || crate::plugins::vcs::branch_menu(room),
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
        .child(when(store::build_busy, || {
            command_menu_action(
                Some(Lucide::Square),
                "panels.build_cancel",
                store::cancel_active_build,
            )
            .disabled(store::cancelling)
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
                            icon_menu_check_action(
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
                "debugger.apply",
                store::apply_changes,
            )
            .disabled(|| !store::can_reload()),
        )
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
        .child(when(store::build_busy, || {
            toolbar_action(
                Lucide::Square,
                "panels.build_cancel",
                store::cancel_active_build,
            )
            .disabled(store::cancelling)
            .style_when(store::cancelling, |s| s.opacity(0.4))
        }))
        .child(separator())
        .child(module_config_menu())
        .child(device_menu(move || {
            px(((available.get() - 800.) * 0.50 + 144.).clamp(120., 420.))
        }))
        .child(run_actions())
        .child(
            toolbar_action(Lucide::RotateCw, "debugger.apply", store::apply_changes)
                .disabled(|| !store::can_reload())
                .style_when(|| !store::can_reload(), |s| s.opacity(0.38)),
        )
        .child(variant_menu())
        .child(toolbar_action(
            Lucide::ShieldCheck,
            "toolbar.lint",
            store::trigger_lint,
        ))
}

fn run_actions() -> impl IntoElement {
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
        .child(
            when(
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
                                toolbar_action(
                                    Lucide::Pause,
                                    "panels.debug_pause",
                                    store::debug_pause,
                                )
                                .disabled(|| !store::can_pause())
                            }),
                        )
                        .child(toolbar_action(
                            Lucide::Square,
                            "panels.debug_stop",
                            store::stop_debugging,
                        ))
                },
            )
            .otherwise(|| {
                task_action(Lucide::Bug, "toolbar.debug", store::trigger_debug, |job| {
                    job == Some(Activity::Debug)
                })
            }),
        )
}

fn build_menu() -> impl IntoElement {
    when(
        move || {
            matches!(
                store::activity(),
                Some(Activity::Build(_) | Activity::Native(_))
            )
        },
        || {
            view()
                .test_id("toolbar.build.progress")
                .accessible(true)
                .label(store::progress_label)
                .tooltip(hint_tooltip(store::progress_label))
                .size(px(30.))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(|| theme().radius)
                .bg(|| theme().ring.opacity(0.12))
                .child(spinner_icon(17., || color(theme().ring)))
        },
    )
    .otherwise(|| {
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
                    .test_id("toolbar.build")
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
                    .hover(|s| s.bg(|| theme().accent))
                    .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                    .tooltip(hint_tooltip_with_shortcut("toolbar.build"))
                    .disabled(store::build_busy)
                    .style_when(store::build_busy, |s| s.opacity(0.38))
                    .child(lucide_icon(Lucide::Hammer, 16.5, || {
                        color(theme().sidebar_foreground)
                    }))
                    .child(lucide_icon(Lucide::ChevronDown, 10., || {
                        color(theme().muted_foreground)
                    })),
            )
            .children(build_items())
    })
}

fn build_items() -> Vec<AnyElement> {
    let mut items = vec![
        project_menu_heading("toolbar.build_menu").into_element(),
        icon_menu_action(
            Some(Lucide::Hammer),
            || {
                SharedString::from(format!(
                    "{} '{}'",
                    nsh_core::t!("toolbar.build_module"),
                    store::selected_module_label()
                ))
            },
            crate::workbench::shortcut("menu.build_target")
                .map(|keys| SharedString::from(key_label(&keys))),
            store::trigger_build,
        )
        .disabled(store::build_busy)
        .into_element(),
        context_submenu(
            Some(Lucide::Package),
            tr("run_config.build_as"),
            BuildTarget::ALL.map(|target| {
                icon_menu_action(
                    Some(Lucide::Package),
                    target.as_str().to_uppercase(),
                    None,
                    move || store::build_as(target),
                )
                .disabled(store::build_busy)
                .into_element()
            }),
        )
        .into_element(),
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
                    let mark =
                        profiles::selected_variant(&product, &target).then_some(Lucide::Check);
                    crate::controls::context_menu_action(
                        mark,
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
                crate::controls::context_menu_action(
                    (profiles::mode() == mode).then_some(Lucide::Check),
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
        context_submenu(
            Some(Lucide::Package),
            tr("run_config.build_as"),
            BuildTarget::ALL.map(|target| {
                icon_menu_action(
                    Some(Lucide::Package),
                    target.as_str().to_uppercase(),
                    None,
                    move || store::build_as(target),
                )
                .disabled(store::build_busy)
                .into_element()
            }),
        )
        .into_element(),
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
        view()
            .w_full()
            .flex_col()
            .child(menu_bar_row())
            .child(when(store::show_settings_modal, || text("settings opened")))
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
}
