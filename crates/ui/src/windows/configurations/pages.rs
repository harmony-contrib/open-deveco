//! Run/Debug pages. Keep the tab bar and name outside the scrolling form.
use super::*;
use nsh_core::file_dialog::OpenDialog;
use open_deveco_core::{DebuggerType, Sanitizer};

macro_rules! check {
    ($key:literal,$field:ident) => {
        option_checkbox(
            concat!("run_config.", $key),
            || profiles::draft().config.$field,
            |v| profiles::update(|d| d.config.$field = v),
        )
    };
}

fn fold(key: &'static str, initially: bool, body: impl Fn() -> View + 'static) -> View {
    let open = signal(initially);
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            button()
                .on_press(move || open.set(!open.get()))
                .w_full()
                .h(px(26.))
                .px_1()
                .rounded(px(4.))
                .justify_start()
                .flex_row()
                .items_center()
                .gap_1()
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .child(lucide_icon(
                    move || {
                        if open.get() {
                            Lucide::ChevronDown
                        } else {
                            Lucide::ChevronRight
                        }
                    },
                    14.,
                    || color(theme().foreground),
                ))
                .child(section(key)),
        )
        .child(when(move || open.get(), body))
}

fn hint(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(12.))
        .text_color(|| theme().muted_foreground)
}

fn native_build() -> bool {
    !matches!(profiles::draft().config.target, BuildTarget::ArkUiX(_))
}

pub(super) fn general() -> impl IntoElement {
    form()
        .child(picker("run_config.module", Field::Module))
        .child(picker("run_config.product", Field::Product))
        .child(picker("run_config.target", Field::Target))
        .child(when(
            || profiles::draft().config.target == BuildTarget::Hap,
            deploy_options,
        ))
        .child(when(native_build, || {
            fold("run_config.environment", false, environment)
        }))
        .child(fold("run_config.before", true, || {
            form()
                .child(when(native_build, || {
                    form()
                        .child(indented(check!("sync_first", sync_before_build)))
                        .child(indented(check!("clean_first", clean_before_build)))
                }))
                .child(indented(check!("activate", activate_output)))
        }))
        .child(
            when(native_build, || section("run_config.build_settings"))
                .otherwise(|| section("cross.build_settings")),
        )
        .child(when(native_build, || {
            form().child(row(
                "hvigor.backend",
                view().flex_row().flex_wrap().gap_1().children(
                    [
                        (None, nsh_core::t!("hvigor.default")),
                        (
                            Some(open_deveco_core::BuildBackend::Arkdown),
                            "Arkdown".into(),
                        ),
                        (
                            Some(open_deveco_core::BuildBackend::Hvigor),
                            "Hvigor".into(),
                        ),
                    ]
                    .map(|(backend, label)| {
                        crate::controls::scope_chip(
                            label,
                            move || profiles::draft().config.build_backend == backend,
                            move || profiles::update(|d| d.config.build_backend = backend),
                        )
                        .into_element()
                    }),
                ),
            ))
        }))
        .child(row("run_config.output", artifact_picker()))
        .child(picker("run_config.mode", Field::Mode))
        .child(when(
            || {
                matches!(
                    profiles::draft().config.target,
                    BuildTarget::ArkUiX(
                        open_deveco_core::arkui_x::ArkUiXTarget::IosDevice
                            | open_deveco_core::arkui_x::ArkUiXTarget::IosFramework
                    )
                )
            },
            || indented(check!("sign", sign)),
        ))
        .child(when(native_build, || {
            form()
                .child(row(
                    "run_config.build_flags",
                    text_field()
                        .w_full()
                        .placeholder(tr_string("hvigor.flags_hint"))
                        .value(|| profiles::draft().build_flags)
                        .on_change(|v: &str| profiles::update(|d| d.build_flags = v.into())),
                ))
                .child(when(
                    || profiles::draft().config.target != BuildTarget::Har,
                    || indented(check!("sign", sign)),
                ))
                .child(hint("run_config.sign_hint"))
        }))
        .child(when(
            || {
                profiles::draft().config.target == BuildTarget::Hap
                    && profiles::draft().config.build_mode == open_deveco_core::BuildMode::Debug
            },
            || indented(check!("auto_apply", auto_apply)),
        ))
}

fn deploy_options() -> impl IntoElement {
    use Deployment::*;
    let options = [
        (InstallAndLaunch, false, "run_config.default_ability"),
        (InstallAndLaunch, true, "run_config.specified"),
        (InstallOnly, false, "run_config.install"),
        (LaunchOnly, true, "run_config.launch"),
    ];
    form()
        .child(section("run_config.installation"))
        .child(when(
            || profiles::draft().config.deployment != LaunchOnly,
            || {
                form()
                    .child(indented(check!("replace", replace)))
                    .child(indented(check!("dependencies", auto_dependencies)))
                    .child(indented(check!("webview", auto_webview)))
                    .child(row(
                        "run_config.debug_line",
                        view()
                            .flex_row()
                            .gap_2()
                            .items_center()
                            .child(
                                nsh_base::checkbox()
                                    .disabled(true)
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .opacity(0.55)
                                    .indicator_style(|s| {
                                        s.size(px(16.))
                                            .border_1()
                                            .border_color(|| theme().input)
                                            .rounded(px(3.))
                                    })
                                    .child(text(tr("run_config.enable_line")).text_size(px(13.))),
                            )
                            .child(hint("run_config.line_reason")),
                    ))
                    .child(row(
                        "run_config.install_flags",
                        text_field()
                            .w_full()
                            .h(px(28.))
                            .placeholder(tr_string("run_config.install_hint"))
                            .value(|| profiles::draft().install_flags)
                            .on_change(|v: &str| profiles::update(|d| d.install_flags = v.into())),
                    ))
            },
        ))
        .child(section("run_config.startup"))
        .child(row(
            "run_config.deploy",
            popup_menu()
                .trigger(trigger("run_config.deploy", move || {
                    let c = profiles::draft().config;
                    let key = options
                        .iter()
                        .find(|(mode, s, _)| {
                            *mode == c.deployment
                                && (*mode != InstallAndLaunch || *s == c.specified_ability)
                        })
                        .unwrap()
                        .2;
                    nsh_core::t!(key)
                }))
                .children(options.map(|(mode, specified, key)| {
                    menu_action(tr(key), move || {
                        profiles::update(|d| {
                            d.config.deployment = mode;
                            d.config.specified_ability = specified;
                        })
                    })
                    .into_element()
                })),
        ))
        .child(when(
            || profiles::draft().config.specified_ability,
            || {
                when(
                    || profiles::options(Field::Ability).is_empty(),
                    || {
                        row(
                            "run_config.ability",
                            text_field()
                                .w_full()
                                .value(|| profiles::draft().config.ability_name)
                                .on_change(|v: &str| profiles::set(Field::Ability, v)),
                        )
                    },
                )
                .otherwise(|| picker("run_config.ability", Field::Ability))
            },
        ))
        .child(when(
            || profiles::draft().config.deployment != InstallOnly,
            || {
                row(
                    "run_config.launch_flags",
                    text_field()
                        .w_full()
                        .h(px(28.))
                        .placeholder(tr_string("run_config.launch_hint"))
                        .value(|| profiles::draft().launch_flags)
                        .on_change(|v: &str| profiles::update(|d| d.launch_flags = v.into())),
                )
            },
        ))
}

fn environment() -> View {
    view()
        .w_full()
        .flex_col()
        .border_1()
        .border_color(|| theme().border)
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .px_2()
                .child(text(tr("run_config.name")).flex_1().text_size(px(12.)))
                .child(text(tr("run_config.value")).flex_1().text_size(px(12.)))
                .child(icon_button(
                    Lucide::Plus,
                    tr("run_config.add_env"),
                    || false,
                    || profiles::update(|d| d.config.environment.push(Default::default())),
                )),
        )
        .child(each(
            || (0..profiles::draft().config.environment.len()).collect::<Vec<_>>(),
            |i| *i,
            |item, _| {
                let i = item.get_untracked();
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .child(
                        text_field()
                            .flex_1()
                            .value(move || {
                                profiles::draft()
                                    .config
                                    .environment
                                    .get(i)
                                    .map(|e| e.0.clone())
                                    .unwrap_or_default()
                            })
                            .on_change(move |v: &str| {
                                profiles::update(|d| d.config.environment[i].0 = v.into())
                            }),
                    )
                    .child(
                        text_field()
                            .flex_1()
                            .value(move || {
                                profiles::draft()
                                    .config
                                    .environment
                                    .get(i)
                                    .map(|e| e.1.clone())
                                    .unwrap_or_default()
                            })
                            .on_change(move |v: &str| {
                                profiles::update(|d| d.config.environment[i].1 = v.into())
                            }),
                    )
                    .child(icon_button(
                        Lucide::Minus,
                        tr("run_config.remove_env"),
                        || false,
                        move || {
                            profiles::update(|d| {
                                d.config.environment.remove(i);
                            })
                        },
                    ))
            },
        ))
}

pub(super) fn debugger() -> impl IntoElement {
    use DebuggerType::*;
    let modes = [
        (Auto, "run_config.detect"),
        (ArkTs, "run_config.arkts"),
        (Native, "run_config.native"),
        (Dual, "attach.dual"),
    ];
    form()
        .child(row(
            "run_config.debug_type",
            popup_menu()
                .trigger(trigger("run_config.debug_type", move || {
                    let key = modes
                        .iter()
                        .find(|(ty, _)| *ty == profiles::draft().config.debugger)
                        .unwrap()
                        .1;
                    nsh_core::t!(key)
                }))
                .children(modes.map(|(ty, key)| {
                    menu_action(tr(key), move || {
                        profiles::update(|d| d.config.debugger = ty)
                    })
                    .into_element()
                })),
        ))
        .child(when(
            || profiles::draft().config.debugger != ArkTs,
            || {
                form()
                    .child(indented(check!("globals", show_globals)))
                    .child(section("run_config.symbols"))
                    .child(symbols())
                    .child(row(
                        "run_config.channels",
                        check!("packets", lldb_log_packets),
                    ))
                    .child(row(
                        "run_config.port",
                        text_field()
                            .w(px(100.))
                            .value(|| profiles::draft().config.lldb_port.to_string())
                            .on_change(|v: &str| {
                                if let Ok(port) = v.parse() {
                                    profiles::update(|d| d.config.lldb_port = port)
                                }
                            }),
                    ))
                    .child(hint("run_config.lldb_hint"))
            },
        ))
}

fn symbols() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().background)
        .child(
            view()
                .flex_row()
                .w_full()
                .bg(|| theme().card)
                .child(icon_button(
                    Lucide::Plus,
                    tr("run_config.add_dir"),
                    || false,
                    || {
                        spawn(async move {
                            match pick_paths(OpenDialog::folders()).await {
                                Ok(Some(paths)) => profiles::update(|d| {
                                    for path in paths {
                                        let dir = path.display().to_string();
                                        if !d.config.symbol_directories.contains(&dir) {
                                            d.config.symbol_directories.push(dir);
                                        }
                                    }
                                }),
                                Ok(None) => {}
                                Err(e) => profiles::show_error(e.to_string()),
                            }
                        });
                    },
                )),
        )
        .child(view().w_full().min_h(px(96.)).flex_col().child(each(
            || {
                profiles::draft()
                    .config
                    .symbol_directories
                    .into_iter()
                    .enumerate()
                    .collect::<Vec<_>>()
            },
            |(i, _)| *i,
            |item, _| {
                let i = item.get_untracked().0;
                view()
                    .w_full()
                    .pl_2()
                    .flex_row()
                    .items_center()
                    .child(
                        text(move || item.get().1)
                            .text_size(px(13.))
                            .truncate()
                            .flex_1(),
                    )
                    .child(
                        icon_button(
                            Lucide::ArrowUp,
                            tr("run_config.up"),
                            || false,
                            move || {
                                profiles::update(|d| d.config.symbol_directories.swap(i, i - 1))
                            },
                        )
                        .disabled(move || i == 0),
                    )
                    .child(
                        icon_button(
                            Lucide::ArrowDown,
                            tr("run_config.down"),
                            || false,
                            move || {
                                profiles::update(|d| d.config.symbol_directories.swap(i, i + 1))
                            },
                        )
                        .disabled(move || {
                            i + 1 >= profiles::draft().config.symbol_directories.len()
                        }),
                    )
                    .child(icon_button(
                        Lucide::Minus,
                        tr("run_config.remove_dir"),
                        || false,
                        move || {
                            profiles::update(|d| {
                                d.config.symbol_directories.remove(i);
                            })
                        },
                    ))
            },
        )))
}

pub(super) fn multi() -> impl IntoElement {
    form()
        .child(check!("multi_enabled", multi_deploy))
        .child(when(
            || profiles::draft().config.multi_deploy,
            || {
                form()
                    .child(option_checkbox(
                        "run_config.all_modules",
                        || {
                            let c = profiles::draft().config;
                            profiles::deployable_modules()
                                .iter()
                                .all(|m| m == &c.module_name || c.deploy_modules.contains(m))
                        },
                        |on| {
                            let mut modules = profiles::deployable_modules();
                            profiles::update(|d| {
                                modules.retain(|m| on && *m != d.config.module_name);
                                d.config.deploy_modules = modules;
                            })
                        },
                    ))
                    .child(
                        view()
                            .w_full()
                            .flex_col()
                            .border_1()
                            .border_color(|| theme().border)
                            .bg(|| theme().background)
                            .child(
                                view()
                                    .w_full()
                                    .bg(|| theme().card)
                                    .p_2()
                                    .child(text(tr("run_config.module")).text_size(px(13.))),
                            )
                            .child(each(
                                profiles::deployable_modules,
                                |m| m.clone(),
                                |item, _| {
                                    let main =
                                        move || profiles::draft().config.module_name == item.get();
                                    let checked = move || {
                                        main()
                                            || profiles::draft()
                                                .config
                                                .deploy_modules
                                                .contains(&item.get())
                                    };
                                    button()
                                        .w_full()
                                        .h(px(28.))
                                        .flex_row()
                                        .px_2()
                                        .items_center()
                                        .justify_start()
                                        .gap_2()
                                        .rounded(px(4.))
                                        .hover(|s| s.bg(|| theme().accent))
                                        .focus_visible(|s| {
                                            s.outline(px(2.)).outline_color(|| theme().ring)
                                        })
                                        .disabled(main)
                                        .selected(checked)
                                        .style_when(main, |s| s.opacity(0.65))
                                        .on_press(move || {
                                            let name = item.get();
                                            profiles::update(|d| {
                                                let v = &mut d.config.deploy_modules;
                                                if v.contains(&name) {
                                                    v.retain(|m| *m != name)
                                                } else {
                                                    v.push(name)
                                                }
                                            })
                                        })
                                        .child(lucide_icon(
                                            move || {
                                                if checked() {
                                                    Lucide::SquareCheck
                                                } else {
                                                    Lucide::Square
                                                }
                                            },
                                            16.,
                                            || color(theme().ring),
                                        ))
                                        .child(text(move || item.get()).text_size(px(13.)))
                                },
                            )),
                    )
            },
        ))
}

pub(super) fn diagnostics() -> impl IntoElement {
    use Sanitizer::*;
    form()
        .child(section("run_config.runtime"))
        .children(
            [
                (Address, "run_config.asan"),
                (Thread, "run_config.tsan"),
                (Undefined, "run_config.ubsan"),
                (HardwareAddress, "run_config.hwasan"),
            ]
            .map(|(value, key)| {
                indented(option_checkbox(
                    key,
                    move || profiles::draft().config.sanitizer == Some(value),
                    move |on| profiles::update(|d| d.config.sanitizer = on.then_some(value)),
                ))
                .into_element()
            }),
        )
        .child(section("run_config.ark_runtime"))
        .child(indented(check!("thread_check", multi_thread_check)))
        .child(indented(check!("enhanced", enhanced_error)))
        .child(section("run_config.test"))
        .child(indented(check!("black", black_coverage)))
        .child(indented(check!("binxo", binxo)))
}
