//! Run/Debug pages. Keep the tab bar and name outside the scrolling form.
use super::*;
use nsh_core::file_dialog::OpenDialog;
use open_deveco_core::{BuildBackend, DebuggerType, Sanitizer};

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
    fold_with(key, signal(initially), body)
}

fn fold_with(key: &'static str, open: Signal<bool>, body: impl Fn() -> View + 'static) -> View {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            button()
                .on_press(move || open.set(!open.get()))
                .cursor_pointer()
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

fn arkdown_build() -> bool {
    let config = profiles::draft().config;
    !matches!(config.target, BuildTarget::ArkUiX(_))
        && config
            .build_backend
            .unwrap_or_else(|| store::current_toolchain().build_backend)
            == BuildBackend::Arkdown
}

pub(super) fn general() -> impl IntoElement {
    let env_open = signal(false);
    effect(move || {
        if matches!(
            profiles::active_issue().map(|issue| issue.field),
            Some(ValidationField::EnvironmentKey(_))
        ) {
            env_open.set(true);
        }
    });
    form()
        .child(row(
            "run_config.type",
            view().flex_row().flex_wrap().gap_1().children(
                open_deveco_core::RunConfigurationKind::ALL.map(|kind| {
                    crate::controls::scope_chip(
                        nsh_core::t!(kind.label_key()),
                        move || profiles::draft().config.kind == kind,
                        move || profiles::update(|d| d.config.kind = kind),
                    )
                    .test_id(&format!("run-config-kind-{kind:?}"))
                    .into_element()
                }),
            ),
        ))
        .child(when(
            || profiles::draft().config.kind == open_deveco_core::RunConfigurationKind::HvigorTask,
            || {
                row(
                    "run_config.hvigor_task",
                    form_text_field()
                        .test_id("run-config-hvigor-task")
                        .w_full()
                        .placeholder(tr_string("run_config.hvigor_task_hint"))
                        .value(|| profiles::draft().config.hvigor_task)
                        .on_change(|v: &str| {
                            profiles::update(|d| d.config.hvigor_task = v.to_owned())
                        }),
                )
            },
        ))
        .child(when(
            || {
                matches!(
                    profiles::draft().config.kind,
                    open_deveco_core::RunConfigurationKind::OhosTest
                        | open_deveco_core::RunConfigurationKind::LocalTest
                )
            },
            || {
                row(
                    "run_config.test_filter",
                    form_text_field()
                        .test_id("run-config-test-filter")
                        .w_full()
                        .placeholder(tr_string("run_config.test_filter_hint"))
                        .value(|| profiles::draft().config.test_filter)
                        .on_change(|v: &str| {
                            profiles::update(|d| d.config.test_filter = v.to_owned())
                        }),
                )
            },
        ))
        .child(when(
            || profiles::draft().config.kind == open_deveco_core::RunConfigurationKind::Attach,
            || {
                row(
                    "run_config.attach_process",
                    form_text_field()
                        .test_id("run-config-attach-process")
                        .w_full()
                        .placeholder(tr_string("run_config.attach_process_hint"))
                        .value(|| profiles::draft().config.attach_process)
                        .on_change(|v: &str| {
                            profiles::update(|d| d.config.attach_process = v.to_owned())
                        }),
                )
            },
        ))
        .child(when(
            || profiles::draft().config.kind == open_deveco_core::RunConfigurationKind::Compound,
            compound_targets,
        ))
        .child(when(
            || profiles::draft().config.kind == open_deveco_core::RunConfigurationKind::Plugin,
            plugin_configuration_form,
        ))
        .child(when(
            || profiles::kind_relevance(profiles::draft().config.kind).module,
            || picker("run_config.module", Field::Module),
        ))
        .child(when(
            || profiles::kind_relevance(profiles::draft().config.kind).product,
            || picker("run_config.product", Field::Product),
        ))
        .child(when(
            || profiles::kind_relevance(profiles::draft().config.kind).target,
            || picker("run_config.target", Field::Target),
        ))
        .child(when(
            || {
                profiles::kind_relevance(profiles::draft().config.kind).deployment
                    && profiles::draft().config.target == BuildTarget::Hap
            },
            deploy_options,
        ))
        .child(when(
            || {
                profiles::kind_relevance(profiles::draft().config.kind).environment
                    && native_build()
            },
            move || fold_with("run_config.environment", env_open, environment),
        ))
        .child(fold("run_config.before", true, before_launch_pipeline))
        .child(when(
            || profiles::kind_relevance(profiles::draft().config.kind).build_section(),
            || {
                when(native_build, || {
                    when(
                        || {
                            matches!(
                                profiles::draft().config.kind,
                                open_deveco_core::RunConfigurationKind::App
                                    | open_deveco_core::RunConfigurationKind::Native
                            )
                        },
                        || {
                            when(arkdown_build, || section("run_config.build_settings"))
                                .otherwise(|| section("run_config.hvigor_build"))
                        },
                    )
                    .otherwise(|| section("run_config.hvigor_build"))
                })
                .otherwise(|| section("cross.build_settings"))
            },
        ))
        .child(when(
            || {
                let relevance = profiles::kind_relevance(profiles::draft().config.kind);
                relevance.build_backend && native_build()
            },
            || {
                form().child(row(
                    "hvigor.backend",
                    view().flex_row().flex_wrap().gap_1().children(
                        [
                            (None, nsh_core::t!("hvigor.default")),
                            (Some(BuildBackend::Arkdown), "Arkdown".into()),
                            (Some(BuildBackend::Hvigor), "Hvigor".into()),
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
            },
        ))
        .child(when(
            || profiles::kind_relevance(profiles::draft().config.kind).build_target,
            || row("run_config.output", artifact_picker()),
        ))
        .child(when(
            || profiles::kind_relevance(profiles::draft().config.kind).mode,
            || picker("run_config.mode", Field::Mode),
        ))
        .child(when(
            || {
                let relevance = profiles::kind_relevance(profiles::draft().config.kind);
                relevance.sign
                    && matches!(
                        profiles::draft().config.target,
                        BuildTarget::ArkUiX(
                            open_deveco_core::arkui_x::ArkUiXTarget::AndroidApk
                                | open_deveco_core::arkui_x::ArkUiXTarget::AndroidAab
                                | open_deveco_core::arkui_x::ArkUiXTarget::IosDevice
                                | open_deveco_core::arkui_x::ArkUiXTarget::IosFramework
                        )
                    )
            },
            || indented(check!("sign", sign).test_id("run-config-sign")),
        ))
        .child(when(
            || {
                let relevance = profiles::kind_relevance(profiles::draft().config.kind);
                relevance.build_flags && !native_build()
            },
            || {
                row(
                    "run_config.build_flags",
                    validated_text_field(ValidationField::BuildFlags)
                        .test_id("run-config-build-flags")
                        .w_full()
                        .placeholder(tr_string("cross.flags_hint"))
                        .value(|| profiles::draft().build_flags)
                        .on_change(|v: &str| profiles::update(|d| d.build_flags = v.into())),
                )
            },
        ))
        .child(when(
            || {
                let relevance = profiles::kind_relevance(profiles::draft().config.kind);
                relevance.build_section() && native_build()
            },
            || {
                form()
                    .child(when(
                        || profiles::kind_relevance(profiles::draft().config.kind).build_flags,
                        || {
                            row(
                                "run_config.build_flags",
                                validated_text_field(ValidationField::BuildFlags)
                                    .test_id("run-config-build-flags")
                                    .w_full()
                                    .placeholder(tr_string("hvigor.flags_hint"))
                                    .value(|| profiles::draft().build_flags)
                                    .on_change(|v: &str| {
                                        profiles::update(|d| d.build_flags = v.into())
                                    }),
                            )
                        },
                    ))
                    .child(when(
                        || profiles::kind_relevance(profiles::draft().config.kind).sign,
                        || {
                            form()
                                .child(indented(check!("sign", sign).test_id("run-config-sign")))
                                .child(hint("run_config.sign_hint"))
                        },
                    ))
            },
        ))
        .child(when(
            || {
                let config = profiles::draft().config;
                profiles::kind_relevance(config.kind).auto_apply
                    && config.target == BuildTarget::Hap
                    && config.build_mode == open_deveco_core::BuildMode::Debug
            },
            || indented(check!("auto_apply", auto_apply)),
        ))
}

fn compound_targets() -> View {
    let available = computed(|| {
        let current = profiles::draft().config.name;
        profiles::rows()
            .1
            .into_iter()
            .filter(|n| *n != current)
            .collect::<Vec<_>>()
    });
    form()
        .child(section("run_config.compound_targets"))
        .child(dynamic(move || {
            available
                .get()
                .into_iter()
                .map(|name| {
                    let toggle_name = name.clone();
                    let label_name = name.clone();
                    let checked_name = name.clone();
                    indented(crate::controls::labeled_checkbox(
                        move || label_name.clone().into(),
                        move || {
                            profiles::draft()
                                .config
                                .compound_targets
                                .contains(&checked_name)
                        },
                        move |checked| {
                            profiles::update(|d| {
                                if checked {
                                    if !d.config.compound_targets.contains(&toggle_name) {
                                        d.config.compound_targets.push(toggle_name.clone());
                                    }
                                } else {
                                    d.config.compound_targets.retain(|n| n != &toggle_name);
                                }
                            });
                        },
                    ))
                    .into_element()
                })
                .collect::<Vec<_>>()
        }))
}

fn step_label(step: &open_deveco_core::BeforeLaunchStep) -> String {
    use open_deveco_core::BeforeLaunchStep;
    match step {
        BeforeLaunchStep::Build => nsh_core::t!("run_config.step_build"),
        BeforeLaunchStep::SyncProject => nsh_core::t!("run_config.sync_first"),
        BeforeLaunchStep::CleanBuild => nsh_core::t!("run_config.clean_first"),
        BeforeLaunchStep::HvigorTask { name, module } => match module {
            Some(m) => format!("Hvigor: {m}:{name}"),
            None => format!("Hvigor: {name}"),
        },
        BeforeLaunchStep::ExternalTool { command } => super::tool_picker::step_label(command),
        BeforeLaunchStep::RunConfiguration { name } => profiles::configuration_step_label(name),
    }
}

fn output_activation() -> View {
    let checked = |value: bool| {
        if value {
            nsh_core::Checked::True
        } else {
            nsh_core::Checked::False
        }
    };
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(
            state_checkbox(
                tr("run_config.activate"),
                move || checked(profiles::draft().config.activate_output),
                || false,
                |value| profiles::update(|d| d.config.activate_output = value),
            )
            .test_id("run_config.activate"),
        )
        .child(
            state_checkbox(
                tr("run_config.focus"),
                move || checked(profiles::draft().config.focus_output),
                || false,
                |value| profiles::update(|d| d.config.focus_output = value),
            )
            .test_id("run_config.focus"),
        )
        .child(when(
            || !profiles::draft().config.activate_output,
            || hint("run_config.focus_hint"),
        ))
}

fn before_launch_pipeline() -> View {
    use open_deveco_core::BeforeLaunchStep;
    form()
        .child(when(
            || {
                profiles::kind_relevance(profiles::draft().config.kind).before_launch
                    && native_build()
            },
            || {
                form()
                    .child(indented(
                        option_checkbox(
                            "run_config.sync_first",
                            || profiles::draft().config.sync_before_build,
                            |value| profiles::update(|d| d.set_sync_before_build(value)),
                        )
                        .test_id("run_config.sync_first"),
                    ))
                    .child(indented(
                        option_checkbox(
                            "run_config.clean_first",
                            || profiles::draft().config.clean_before_build,
                            |value| profiles::update(|d| d.set_clean_before_build(value)),
                        )
                        .test_id("run_config.clean_first"),
                    ))
            },
        ))
        .child(when(
            || profiles::kind_relevance(profiles::draft().config.kind).output_activation,
            || indented(output_activation()),
        ))
        .child(indented(
            check!("show_before_launch", show_before_launch)
                .test_id("run_config.show_before_launch"),
        ))
        .child(when(
            || profiles::kind_relevance(profiles::draft().config.kind).before_launch,
            || {
                form()
                    .child(dynamic(|| {
                        let steps = profiles::draft().config.before_launch;
                        let len = steps.len();
                        steps
                            .into_iter()
                            .enumerate()
                            .map(|(i, step)| {
                                let edit_kind = match &step {
                                    BeforeLaunchStep::ExternalTool { .. } => Some(0),
                                    BeforeLaunchStep::RunConfiguration { .. } => Some(1),
                                    BeforeLaunchStep::HvigorTask { .. } => Some(2),
                                    _ => None,
                                };
                                let row_label = step_label(&step);
                                let remove_step = step.clone();
                                row_view()
                                    .w_full()
                                    .gap_1()
                                    .child(
                                        text(SharedString::from(format!(
                                            "{}. {}",
                                            i + 1,
                                            row_label
                                        )))
                                        .test_id(&format!("run_config.step.{i}"))
                                        .flex_1()
                                        .truncate()
                                        .text_size(px(12.)),
                                    )
                                    .child(when(
                                        move || edit_kind.is_some(),
                                        move || {
                                            icon_button(
                                                Lucide::Pencil,
                                                tr("run_config.edit_step"),
                                                || false,
                                                move || match edit_kind {
                                                    Some(1) => {
                                                        profiles::open_configuration_picker(Some(i))
                                                    }
                                                    Some(2) => {
                                                        profiles::open_hvigor_task_picker(Some(i))
                                                    }
                                                    _ => {
                                                        profiles::open_external_tool_picker(Some(i))
                                                    }
                                                },
                                            )
                                            .test_id(&format!("run_config.edit_step.{i}"))
                                        },
                                    ))
                                    .child(
                                        icon_button(
                                            Lucide::ArrowUp,
                                            tr("run_config.move_up"),
                                            || false,
                                            move || {
                                                profiles::update(|d| {
                                                    if i > 0 && i < d.config.before_launch.len() {
                                                        d.config.before_launch.swap(i - 1, i);
                                                    }
                                                });
                                            },
                                        )
                                        .disabled(move || i == 0),
                                    )
                                    .child(
                                        icon_button(
                                            Lucide::ArrowDown,
                                            tr("run_config.move_down"),
                                            || false,
                                            move || {
                                                profiles::update(|d| {
                                                    if i + 1 < d.config.before_launch.len() {
                                                        d.config.before_launch.swap(i, i + 1);
                                                    }
                                                });
                                            },
                                        )
                                        .disabled(move || i + 1 >= len),
                                    )
                                    .child(
                                        icon_button(
                                            Lucide::Trash,
                                            move || {
                                                SharedString::from(nsh_core::t!(
                                                    "run_config.remove_step",
                                                    step = step_label(&remove_step)
                                                ))
                                            },
                                            || false,
                                            move || {
                                                profiles::update(|d| {
                                                    d.remove_before_launch_step(i);
                                                });
                                            },
                                        )
                                        .test_id(&format!("run_config.remove_step.{i}")),
                                    )
                                    .into_element()
                            })
                            .collect::<Vec<_>>()
                    }))
                    .child(indented(
                        popup_menu()
                            .trigger(
                                view()
                                    .test_id("before-launch-add")
                                    .accessible(true)
                                    .focusable(true)
                                    .cursor_pointer()
                                    .h(px(26.))
                                    .px_2()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(|| theme().border)
                                    .hover(|s| s.bg(|| theme().accent))
                                    .focus_visible(|s| {
                                        s.outline(px(2.)).outline_color(|| theme().ring)
                                    })
                                    .child(lucide_icon(Lucide::Plus, 12., || {
                                        color(theme().foreground)
                                    }))
                                    .child(text(tr("run_config.add_step")).text_size(px(12.))),
                            )
                            .child(
                                menu_action(tr("run_config.step_build"), || {
                                    profiles::update(|d| {
                                        d.push_before_launch_step(BeforeLaunchStep::Build)
                                    })
                                })
                                .test_id("before-launch-add-build"),
                            )
                            .child(
                                menu_action(tr("run_config.sync_first"), || {
                                    profiles::update(|d| {
                                        d.push_before_launch_step(BeforeLaunchStep::SyncProject)
                                    })
                                })
                                .test_id("before-launch-add-sync"),
                            )
                            .child(
                                menu_action(tr("run_config.clean_first"), || {
                                    profiles::update(|d| {
                                        d.push_before_launch_step(BeforeLaunchStep::CleanBuild)
                                    })
                                })
                                .test_id("before-launch-add-clean"),
                            )
                            .child(
                                menu_action(tr("run_config.step_hvigor"), || {
                                    profiles::open_hvigor_task_picker(None)
                                })
                                .test_id("before-launch-add-hvigor"),
                            )
                            .child(
                                menu_action(tr("run_config.step_external"), || {
                                    profiles::open_external_tool_picker(None)
                                })
                                .test_id("before-launch-add-external"),
                            )
                            .child(
                                menu_action(tr("run_config.step_config"), || {
                                    profiles::open_configuration_picker(None)
                                })
                                .test_id("before-launch-add-config")
                                .disabled(move || profiles::configuration_targets().is_empty()),
                            ),
                    ))
            },
        ))
}

fn row_view() -> View {
    view().flex_row().items_center()
}

fn plugin_row(label_text: String, input: impl IntoElement) -> View {
    let narrow = signal(false);
    view()
        .on_layout(move |b: &Bounds<Points>| narrow.set(b.size.width.0 < 420.))
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_3()
        .style_when(move || narrow.get(), |s| s.flex_col().items_start().gap_1())
        .child(
            text(label_text)
                .w(px(146.))
                .style_when(move || narrow.get(), |s| s.w_full())
                .flex_shrink_0()
                .text_size(px(13.5))
                .text_color(|| theme().foreground),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                // `flex_1` leaves a zero flex basis, which is the container's
                // height in a column; restore the content height once stacked.
                .style_when(
                    move || narrow.get(),
                    |s| s.w_full().flex_none().basis(Length::Auto),
                )
                .child(input),
        )
}

fn plugin_configuration_form() -> View {
    let validation_status = signal(Option::<Result<String, String>>::None);
    let validation_seq = signal(0u64);
    let spec_signal = computed(profiles::draft_plugin_run_type);
    effect(move || {
        let _ = profiles::rows().0;
        let cfg = profiles::draft().config;
        let _ = (cfg.plugin_type, cfg.plugin_fields);
        validation_seq.set(validation_seq.get_untracked().wrapping_add(1));
        validation_status.set(None);
    });
    let runnable_info = computed(|| {
        let fields = profiles::draft().config.plugin_fields;
        fields
            .get("_runnable_name")
            .filter(|name| !name.is_empty())
            .map(|name| {
                format!(
                    "{name} ({})",
                    fields
                        .get("_runnable_kind")
                        .map(String::as_str)
                        .unwrap_or_default()
                )
            })
    });
    form()
        .child(section("run_config.plugin_fields"))
        .child(row(
            "run_config.plugin_type",
            popup_menu()
                .trigger(trigger("run_config.plugin_type", move || {
                    profiles::draft_plugin_run_type()
                        .map(|s| s.title)
                        .unwrap_or_else(|| profiles::draft().config.plugin_type)
                }))
                .child(dynamic(move || {
                    let types = profiles::plugin_run_types();
                    if types.is_empty() {
                        return vec![
                            menu_action(tr("run_config.plugin_empty"), || {})
                                .disabled(|| true)
                                .into_element(),
                        ];
                    }
                    let current = profiles::draft().config.plugin_type;
                    types
                        .into_iter()
                        .map(|spec| {
                            let spec_id = spec.id.clone();
                            let active = spec.id == current;
                            icon_menu_radio_action(
                                move || active,
                                spec.title,
                                move || profiles::set_plugin_type(&spec_id),
                            )
                            .into_element()
                        })
                        .collect::<Vec<_>>()
                })),
        ))
        .child(dynamic(move || {
            let Some(spec) = spec_signal.get() else {
                return hint("run_config.plugin_empty").into_element();
            };
            let mut inner = form();
            inner = inner.child(when(
                move || runnable_info.get().is_some(),
                move || {
                    row(
                        "run_config.plugin_runnable",
                        text(move || runnable_info.get().unwrap_or_default())
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    )
                },
            ));
            for field in spec.fields {
                let key = field.key.clone();
                let label_text = if field.label.trim().is_empty() {
                    field.key.clone()
                } else if field.required {
                    format!("{} *", field.label)
                } else {
                    field.label.clone()
                };
                let default_value = field.default_value.clone();
                let placeholder = if field.placeholder.is_empty() {
                    field.help.clone()
                } else {
                    field.placeholder.clone()
                };
                let control: AnyElement = match field.kind {
                    open_deveco_core::plugin::PluginRunFieldKind::Boolean => {
                        let def_bool = default_value == "true" || default_value == "1";
                        let k_read = key.clone();
                        let k_set = key.clone();
                        crate::controls::labeled_checkbox(
                            move || label_text.clone().into(),
                            move || {
                                profiles::draft()
                                    .config
                                    .plugin_fields
                                    .get(&k_read)
                                    .map(|v| v == "true" || v == "1")
                                    .unwrap_or(def_bool)
                            },
                            move |next| {
                                profiles::set_plugin_field(
                                    &k_set,
                                    if next { "true" } else { "false" }.to_owned(),
                                )
                            },
                        )
                        .into_element()
                    }
                    open_deveco_core::plugin::PluginRunFieldKind::Choice => {
                        let k_label = key.clone();
                        let def_label = default_value.clone();
                        let mut menu = popup_menu().trigger(
                            select_trigger()
                                .w(px(248.))
                                .h(px(28.))
                                .child(
                                    text(move || {
                                        profiles::draft()
                                            .config
                                            .plugin_fields
                                            .get(&k_label)
                                            .cloned()
                                            .unwrap_or_else(|| def_label.clone())
                                    })
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(13.)),
                                )
                                .child(lucide_icon(Lucide::ChevronDown, 14., || {
                                    color(theme().muted_foreground)
                                })),
                        );
                        for opt in field.options {
                            let opt_set = opt.clone();
                            let opt_cmp = opt.clone();
                            let k_cmp = key.clone();
                            let k_set = key.clone();
                            let def_cmp = default_value.clone();
                            menu = menu.child(icon_menu_radio_action(
                                move || {
                                    profiles::draft()
                                        .config
                                        .plugin_fields
                                        .get(&k_cmp)
                                        .cloned()
                                        .unwrap_or_else(|| def_cmp.clone())
                                        == opt_cmp
                                },
                                opt,
                                move || profiles::set_plugin_field(&k_set, opt_set.clone()),
                            ));
                        }
                        plugin_row(label_text, menu).into_element()
                    }
                    open_deveco_core::plugin::PluginRunFieldKind::Text
                    | open_deveco_core::plugin::PluginRunFieldKind::Path
                    | open_deveco_core::plugin::PluginRunFieldKind::Env => {
                        let k_val = key.clone();
                        let k_set = key.clone();
                        let k_err = key.clone();
                        let def_val = default_value.clone();
                        let def_err = default_value.clone();
                        let required = field.required;
                        let invalid = move || {
                            required
                                && profiles::is_field_invalid(ValidationField::PluginField)
                                && profiles::draft()
                                    .config
                                    .plugin_fields
                                    .get(&k_err)
                                    .map(|s| s.trim().is_empty())
                                    .unwrap_or_else(|| def_err.trim().is_empty())
                        };
                        let field_input = form_text_field()
                            .test_id(&format!("run-config-plugin-field.{key}"))
                            .w_full()
                            .placeholder(placeholder.clone())
                            .style_when(invalid, |s| s.border_color(|| theme().destructive))
                            .value(move || {
                                profiles::draft()
                                    .config
                                    .plugin_fields
                                    .get(&k_val)
                                    .cloned()
                                    .unwrap_or_else(|| def_val.clone())
                            })
                            .on_change(move |v: &str| {
                                profiles::set_plugin_field(&k_set, v.to_owned());
                            });
                        plugin_row(label_text, field_input).into_element()
                    }
                };
                inner = inner.child(control);
            }
            inner = inner.child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        secondary_button(tr("run_config.plugin_validate"), move || {
                            let seq = validation_seq.get_untracked().wrapping_add(1);
                            validation_seq.set(seq);
                            let cfg = profiles::draft().config;
                            let root = store::current_project_root();
                            spawn(async move {
                                if let Ok(result) =
                                    blocking(move || profiles::validate_plugin_config(&cfg, &root))
                                        .await
                                    && validation_seq.get_untracked() == seq
                                {
                                    validation_status.set(Some(result));
                                }
                            });
                        })
                        .test_id("run-config-plugin-validate"),
                    )
                    .child(dynamic(move || match validation_status.get() {
                        Some(Ok(msg)) => text(msg)
                            .text_size(px(12.))
                            .text_color(crate::theme::success)
                            .into_element(),
                        Some(Err(err)) => text(err)
                            .text_size(px(12.))
                            .text_color(|| theme().destructive)
                            .into_element(),
                        None => view().into_element(),
                    })),
            );
            inner.into_element()
        }))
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
        .child(when(
            || profiles::install_flags_active(&profiles::draft().config),
            || {
                form()
                    .child(section("run_config.installation"))
                    .child(indented(check!("replace", replace)))
                    .child(indented(check!("dependencies", auto_dependencies)))
                    .child(when(
                        || {
                            profiles::draft()
                                .config
                                .supports_debug_line(store::current_toolchain().build_backend)
                        },
                        || row("run_config.debug_line", check!("enable_line", debug_line)),
                    ))
                    .child(row(
                        "run_config.install_flags",
                        validated_text_field(ValidationField::InstallFlags)
                            .test_id("run-config-install-flags")
                            .w_full()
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
                    icon_menu_radio_action(
                        move || {
                            let c = profiles::draft().config;
                            c.deployment == mode
                                && (mode != InstallAndLaunch || c.specified_ability == specified)
                        },
                        tr(key),
                        move || {
                            profiles::update(|d| {
                                d.config.deployment = mode;
                                d.config.specified_ability = specified;
                            })
                        },
                    )
                    .into_element()
                })),
        ))
        .child(when(
            || {
                let c = profiles::draft().config;
                c.deployment != InstallOnly && c.specified_ability
            },
            || {
                when(
                    || profiles::options(Field::Ability).is_empty(),
                    || {
                        row(
                            "run_config.ability",
                            form_text_field()
                                .test_id("run-config-ability")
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
            || profiles::launch_flags_active(&profiles::draft().config),
            || {
                form()
                    .child(indented(
                        check!("webview", auto_webview)
                            .test_id("run-config-auto-webview")
                            .tooltip(crate::controls::hint_tooltip(tr("run_config.webview_tip")))
                            .accessibility_description(tr("run_config.webview_tip")),
                    ))
                    .child(row(
                        "run_config.launch_flags",
                        validated_text_field(ValidationField::LaunchFlags)
                            .test_id("run-config-launch-flags")
                            .w_full()
                            .placeholder(tr_string("run_config.launch_hint"))
                            .value(|| profiles::draft().launch_flags)
                            .on_change(|v: &str| profiles::update(|d| d.launch_flags = v.into())),
                    ))
            },
        ))
}

fn environment() -> View {
    view()
        .w_full()
        .flex_col()
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().background)
        .child(
            view()
                .w_full()
                .h(px(28.))
                .flex_row()
                .items_center()
                .px_2()
                .bg(|| theme().card)
                .border_b_1()
                .border_color(|| theme().border)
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
                        validated_text_field(ValidationField::EnvironmentKey(i))
                            .test_id(&format!("run-config-env-key-{i}"))
                            .flex_1()
                            .min_w(px(0.))
                            .value(move || {
                                profiles::draft()
                                    .config
                                    .environment
                                    .get(i)
                                    .map(|e| e.0.clone())
                                    .unwrap_or_default()
                            })
                            .on_change(move |v: &str| {
                                profiles::update(|d| {
                                    if let Some(entry) = d.config.environment.get_mut(i) {
                                        entry.0 = v.into();
                                    }
                                })
                            }),
                    )
                    .child(
                        form_text_field()
                            .test_id(&format!("run-config-env-value-{i}"))
                            .flex_1()
                            .min_w(px(0.))
                            .value(move || {
                                profiles::draft()
                                    .config
                                    .environment
                                    .get(i)
                                    .map(|e| e.1.clone())
                                    .unwrap_or_default()
                            })
                            .on_change(move |v: &str| {
                                profiles::update(|d| {
                                    if let Some(entry) = d.config.environment.get_mut(i) {
                                        entry.1 = v.into();
                                    }
                                })
                            }),
                    )
                    .child(icon_button(
                        Lucide::Minus,
                        tr("run_config.remove_env"),
                        || false,
                        move || {
                            profiles::update(|d| {
                                if i < d.config.environment.len() {
                                    d.config.environment.remove(i);
                                }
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
        .child(when(
            || profiles::kind_relevance(profiles::draft().config.kind).debugger_type,
            move || {
                row(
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
                            icon_menu_radio_action(
                                move || profiles::draft().config.debugger == ty,
                                tr(key),
                                move || profiles::update(|d| d.config.debugger = ty),
                            )
                            .into_element()
                        })),
                )
            },
        ))
        .child(when(
            || profiles::kind_relevance(profiles::draft().config.kind).debug_options,
            || {
                when(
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
                                validated_text_field(ValidationField::Port)
                                    .test_id("run_config.port")
                                    .w(px(100.))
                                    .value(|| profiles::draft().port)
                                    .on_change(|v: &str| {
                                        profiles::update(|d| d.port = v.to_owned())
                                    }),
                            ))
                            .child(hint("run_config.lldb_hint"))
                    },
                )
            },
        ))
        .child(when(
            || profiles::kind_relevance(profiles::draft().config.kind).show_globals_only,
            || form().child(indented(check!("globals", show_globals))),
        ))
}

#[derive(Clone, Copy)]
enum SymbolAction {
    Remove,
    Up,
    Down,
}

fn edit_symbols(paths: &mut Vec<String>, index: usize, action: SymbolAction) -> Option<String> {
    if index >= paths.len() {
        return None;
    }
    let next = match action {
        SymbolAction::Remove => {
            paths.remove(index);
            index.min(paths.len().saturating_sub(1))
        }
        SymbolAction::Up if index > 0 => {
            paths.swap(index, index - 1);
            index - 1
        }
        SymbolAction::Down if index + 1 < paths.len() => {
            paths.swap(index, index + 1);
            index + 1
        }
        _ => index,
    };
    paths.get(next).cloned()
}

fn symbols() -> impl IntoElement {
    // A selection belongs to a configuration and a path, never a list offset.
    let selected = signal(None::<(usize, String)>);
    let position = computed(move || {
        let (owner, path) = selected.get()?;
        if owner != profiles::rows().0 {
            return None;
        }
        let paths = profiles::draft().config.symbol_directories;
        let index = paths.iter().position(|p| *p == path)?;
        Some((index, paths.len()))
    });
    let mut tools = view()
        .w_full()
        .flex_row()
        .bg(|| theme().card)
        .child(icon_button(
            Lucide::Plus,
            tr("run_config.add_dir"),
            || false,
            move || {
                let root = store::current_project_root();
                let owner = profiles::rows().0;
                spawn(async move {
                    let result = pick_paths(OpenDialog::folders()).await;
                    if !profiles::is_open()
                        || profiles::rows().0 != owner
                        || store::current_project_root() != root
                    {
                        return;
                    }
                    match result {
                        Ok(Some(paths)) => profiles::update(|draft| {
                            let entries = &mut draft.config.symbol_directories;
                            for path in paths {
                                let dir = path.display().to_string();
                                if !entries.contains(&dir) {
                                    entries.push(dir.clone());
                                }
                                selected.set(Some((owner, dir)));
                            }
                        }),
                        Ok(None) => {}
                        Err(e) => profiles::show_error(e.to_string()),
                    }
                });
            },
        ));
    for (action, icon, key) in [
        (SymbolAction::Remove, Lucide::Minus, "run_config.remove_dir"),
        (SymbolAction::Up, Lucide::ArrowUp, "run_config.up"),
        (SymbolAction::Down, Lucide::ArrowDown, "run_config.down"),
    ] {
        tools = tools.child(
            icon_button(
                icon,
                tr(key),
                || false,
                move || {
                    let Some((owner, path)) = selected.get_untracked() else {
                        return;
                    };
                    if owner != profiles::rows().0 {
                        return;
                    }
                    profiles::update(|draft| {
                        let paths = &mut draft.config.symbol_directories;
                        if let Some(index) = paths.iter().position(|item| *item == path) {
                            let next = edit_symbols(paths, index, action);
                            selected.set(next.map(|name| (owner, name)));
                        }
                    });
                },
            )
            .test_id(key)
            .disabled(move || {
                position.get().is_none_or(|(i, n)| match action {
                    SymbolAction::Remove => false,
                    SymbolAction::Up => i == 0,
                    SymbolAction::Down => i + 1 >= n,
                })
            }),
        );
    }
    view()
        .w_full()
        .flex_col()
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().background)
        .child(tools)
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
            move |item, _| {
                let i = item.get_untracked().0;
                let active = move || position.get().is_some_and(|(index, _)| index == i);
                button()
                    .w_full()
                    .min_w(px(0.))
                    .h(px(25.))
                    .px_2()
                    .flex_row()
                    .items_center()
                    .justify_start()
                    .cursor_pointer()
                    .selected(active)
                    .test_id(&format!("run_config.symbol.{i}"))
                    .on_press(move || selected.set(Some((profiles::rows().0, item.get().1))))
                    .bg(move || crate::controls::item_background(active(), false))
                    .hover(move |s| s.bg(move || crate::controls::item_background(active(), true)))
                    .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                    .tooltip(crate::controls::hint_tooltip(move || {
                        SharedString::from(item.get().1)
                    }))
                    .child(
                        text(move || item.get().1)
                            .min_w(px(0.))
                            .flex_1()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(move || crate::controls::item_color(active())),
                    )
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
                    .child(crate::controls::state_checkbox(
                        tr("run_config.all_modules"),
                        || {
                            let c = profiles::draft().config;
                            let modules = profiles::deployable_modules();
                            if modules.is_empty() {
                                return nsh_core::Checked::False;
                            }
                            if modules
                                .iter()
                                .all(|m| *m == c.module_name || c.deploy_modules.contains(m))
                            {
                                nsh_core::Checked::True
                            } else if modules.iter().any(|m| c.deploy_modules.contains(m)) {
                                nsh_core::Checked::Mixed
                            } else {
                                nsh_core::Checked::False
                            }
                        },
                        || profiles::deployable_modules().is_empty(),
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
                                        .cursor_pointer()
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
                                        .child(
                                            text(move || item.get())
                                                .min_w(px(0.))
                                                .truncate()
                                                .text_size(px(13.)),
                                        )
                                },
                            )),
                    )
            },
        ))
}

fn diagnostic(option: impl IntoElement, help: Option<&'static str>) -> View {
    let mut row = view().flex_row().items_center().gap_1().child(option);
    if let Some(key) = help {
        row = row.child(
            view()
                .tooltip(crate::controls::hint_tooltip(tr(key)))
                .child(lucide_icon(Lucide::CircleQuestionMark, 14., || {
                    color(theme().muted_foreground)
                })),
        );
    }
    indented(row)
}

fn sanitizers() -> View {
    use Sanitizer::*;
    let binxo_ref = element_ref();
    attach_validation_focus(binxo_ref, ValidationField::HvigorBinxo);
    form()
        .child(section("run_config.runtime"))
        .children(
            [
                (Address, "run_config.asan", Some("run_config.asan_help")),
                (Thread, "run_config.tsan", None),
                (Undefined, "run_config.ubsan", None),
                (
                    HardwareAddress,
                    "run_config.hwasan",
                    Some("run_config.hwasan_help"),
                ),
            ]
            .map(|(value, key, help)| {
                diagnostic(
                    option_checkbox(
                        key,
                        move || profiles::draft().config.sanitizer == Some(value),
                        move |on| profiles::update(|d| d.config.sanitizer = on.then_some(value)),
                    ),
                    help,
                )
                .into_element()
            }),
        )
        .child(indented(indented(
            check!("binxo", binxo)
                .test_id("run-config-binxo")
                .element_ref(&binxo_ref),
        )))
        .child(when(
            || {
                let config = profiles::draft().config;
                config.binxo
                    && !arkdown_build()
                    && config.sanitizer != Some(Sanitizer::HardwareAddress)
            },
            || indented(hint("run_config.hvigor_binxo")),
        ))
}

pub(super) fn diagnostics() -> impl IntoElement {
    form()
        .child(when(
            || {
                let relevance = profiles::kind_relevance(profiles::draft().config.kind);
                relevance.sanitizers && native_build()
            },
            sanitizers,
        ))
        .child(when(
            || profiles::kind_relevance(profiles::draft().config.kind).launch_diagnostics,
            || {
                form()
                    .child(section("run_config.ark_runtime"))
                    .child(indented(check!("thread_check", multi_thread_check)))
                    .child(diagnostic(
                        check!("enhanced", enhanced_error),
                        Some("run_config.enhanced_help"),
                    ))
            },
        ))
        .child(when(
            || {
                let relevance = profiles::kind_relevance(profiles::draft().config.kind);
                relevance.sanitizers && native_build()
            },
            || {
                form().child(section("run_config.test")).child(diagnostic(
                    check!("black", black_coverage),
                    Some("run_config.black_help"),
                ))
            },
        ))
}

#[test]
fn symbol_actions_reject_stale_indices_and_track_the_neighbour() {
    let mut paths = vec!["one".to_string(), "two".to_string()];
    assert_eq!(edit_symbols(&mut paths, 2, SymbolAction::Remove), None);
    assert_eq!(
        edit_symbols(&mut paths, 0, SymbolAction::Up).as_deref(),
        Some("one")
    );
    assert_eq!(
        edit_symbols(&mut paths, 1, SymbolAction::Down).as_deref(),
        Some("two")
    );
    assert_eq!(
        edit_symbols(&mut paths, 1, SymbolAction::Up).as_deref(),
        Some("two")
    );
    assert_eq!(paths, ["two", "one"]);
    assert_eq!(
        edit_symbols(&mut paths, 1, SymbolAction::Remove).as_deref(),
        Some("two")
    );
    assert_eq!(edit_symbols(&mut paths, 0, SymbolAction::Remove), None);
    assert!(paths.is_empty());
}
