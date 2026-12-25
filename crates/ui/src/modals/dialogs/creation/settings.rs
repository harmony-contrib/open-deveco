use super::*;

pub(super) fn device_label(d: ProjectDevice) -> &'static str {
    match d {
        ProjectDevice::Phone => "Phone",
        ProjectDevice::Tablet => "Tablet",
        ProjectDevice::TwoInOne => "2in1",
        ProjectDevice::Car => "Car",
        ProjectDevice::Wearable => "Wearable",
        ProjectDevice::Tv => "TV",
    }
}

fn devices() -> impl IntoElement {
    let enabled = draft().with_untracked(|s| s.selected.devices.clone());
    let mut row = view().w_full().flex_row().flex_wrap().gap_3();
    for device in enabled {
        row = row.child(crate::controls::state_checkbox(
            move || device_label(device).into(),
            move || {
                if draft().with(|s| s.config.options.device_types.contains(&device)) {
                    nsh_core::Checked::True
                } else {
                    nsh_core::Checked::False
                }
            },
            || draft().with(|s| s.config.options.arkui_x.is_some()),
            move |checked| {
                edit(|c| {
                    let values = &mut c.options.device_types;
                    if c.options.arkui_x.is_some() {
                        return;
                    }
                    values.retain(|d| *d != device);
                    if checked {
                        values.push(device);
                    }
                })
            },
        ));
    }
    row
}

fn sdk_menu(compile: bool) -> impl IntoElement {
    use nsh_base::{SelectEntry, SelectItem, select};
    let current = move || {
        draft().with(|s| {
            let o = &s.config.options;
            if compile {
                o.compile_sdk.clone()
            } else {
                o.compatible_sdk.clone()
            }
        })
    };
    let items = move || {
        draft().with(|s| {
            let o = &s.config.options;
            let target = api_level(&s.sdk, &o.compile_sdk);
            if !compile && o.model == ProjectModel::Fa {
                return (4..=target.min(9))
                    .rev()
                    .map(|api| SelectItem::new(api.to_string(), format!("API {api}")))
                    .collect::<Vec<_>>();
            }
            s.sdk
                .iter()
                .filter(|v| {
                    if compile {
                        (v.installed || s.missing.contains(&"SDK"))
                            && (o.arkui_x.is_none() || v.api >= 10)
                    } else {
                        let floor = if o.arkui_x.is_some() { 10 } else { 9 };
                        v.api >= floor && v.api <= target
                    }
                })
                .map(|v| {
                    SelectItem::new(
                        v.version.clone(),
                        if o.runtime_os == "OpenHarmony" {
                            format!("API {}", v.api)
                        } else {
                            v.version.clone()
                        },
                    )
                })
                .collect()
        })
    };
    // A pointer press on the popup can leave the previous text input editing.
    // Transfer focus before the list handles Home, End, arrows and Return.
    let trigger = element_ref();
    select()
        .test_id(if compile {
            "wizard-compile"
        } else {
            "wizard-compatible"
        })
        .on_open(move || {
            draft().update(|s| s.sdk_open = true);
            nsh_core::element::after_render(move || trigger.focus());
        })
        .on_close(|| draft().update(|s| s.sdk_open = false))
        .w_full()
        .cover(false)
        .items(items)
        .value(move || Some(SharedString::from(current())))
        .accessibility_label(tr(if compile {
            "wizard.compile"
        } else {
            "wizard.compatible"
        }))
        .trigger(
            crate::controls::field_frame()
                .element_ref(&trigger)
                .accessible(true)
                .focusable(true)
                .hover(|s| {
                    s.bg(|| theme().accent)
                        .border_color(|| theme().ring.opacity(0.65))
                })
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .w_full()
                .child(
                    text(move || {
                        let raw = current();
                        draft().with(|s| {
                            if s.config.options.runtime_os == "OpenHarmony" {
                                format!("API {}", api_level(&s.sdk, &raw))
                            } else {
                                raw
                            }
                        })
                    })
                    .flex_1()
                    .text_size(px(13.))
                    .text_color(|| theme().foreground),
                )
                .child(lucide_icon(Lucide::ChevronDown, 14., || {
                    color(theme().muted_foreground)
                })),
        )
        .popup_style(|s| {
            s.p_1()
                .min_w(px(200.))
                .rounded(|| theme().radius)
                .bg(|| theme().popover)
                .border_1()
                .border_color(|| theme().border)
                .shadow_md()
        })
        .list_style(|s| s.max_h(px(256.)))
        .item_class("focus:bg-accent hover:bg-accent")
        .render_item(|e: &SelectEntry| {
            text(e.title.clone())
                .h(px(32.))
                .line_height(px(24.))
                .w_full()
                .px_2()
                .py_1()
                .text_size(px(13.))
                .text_color(|| theme().foreground)
        })
        .on_change(move |value: &Option<SharedString>| {
            let Some(value) = value else {
                return;
            };
            draft().update(|s| {
                s.error = None;
                let o = &mut s.config.options;
                if compile {
                    o.compile_sdk = value.to_string();
                    s.align_model_version();
                    let o = &mut s.config.options;
                    let target = api_level(&s.sdk, &o.compile_sdk);
                    if api_level(&s.sdk, &o.compatible_sdk) > target {
                        o.compatible_sdk = if o.model == ProjectModel::Fa {
                            target.min(9).to_string()
                        } else {
                            o.compile_sdk.clone()
                        };
                    }
                } else {
                    o.compatible_sdk = value.to_string();
                }
            });
        })
}

fn model_menu() -> impl IntoElement {
    let legacy = move || draft().with(|s| s.config.options.model == ProjectModel::Fa);
    let items = [("Stage", ProjectModel::Stage), ("FA", ProjectModel::Fa)]
        .into_iter()
        .map(|(name, model)| {
            menu_action(name, move || {
                let target =
                    draft().with_untracked(|s| api_level(&s.sdk, &s.config.options.compile_sdk));
                edit(|c| {
                    let o = &mut c.options;
                    o.model = model;
                    o.compatible_sdk = if model == ProjectModel::Fa {
                        target.min(9).to_string()
                    } else {
                        o.compile_sdk.clone()
                    };
                })
            })
            .disabled(move || {
                model == ProjectModel::Fa && draft().with(|s| !supports_fa(&s.selected))
            })
            .into_element()
        })
        .collect();
    config_menu(
        Lucide::Layers,
        move || {
            if legacy() {
                "FA".into()
            } else {
                "Stage".into()
            }
        },
        || px(240.),
        items,
    )
}

fn advanced() -> impl IntoElement {
    let mut fields = view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(form_row(
            "project_wizard.runtime",
            config_menu(
                Lucide::Layers,
                || draft().with(|s| s.config.options.runtime_os.clone().into()),
                || px(240.),
                ["HarmonyOS", "OpenHarmony"]
                    .into_iter()
                    .map(|os| {
                        menu_action(os, move || {
                            draft().update(|s| {
                                s.error = None;
                                s.runtime_override = true;
                                s.config.options.runtime_os = os.into();
                                s.align_model_version();
                            })
                        })
                        .into_element()
                    })
                    .collect(),
            ),
        ))
        .child(form_row("wizard.compile", sdk_menu(true)))
        .child(form_row(
            "project_wizard.model_version",
            styled_modal_input(
                || draft().with(|s| s.config.options.model_version.clone()),
                |v| edit(|c| c.options.model_version = v.to_owned()),
                |_| submit(),
                "project_wizard.model_version",
            )
            .test_id("wizard-model-version"),
        ))
        .child(form_row(
            "project_wizard.hypium_version",
            styled_modal_input(
                || draft().with(|s| s.config.options.hypium_version.clone()),
                |v| edit(|c| c.options.hypium_version = v.to_owned()),
                |_| submit(),
                "project_wizard.hypium_version",
            )
            .test_id("wizard-hypium-version"),
        ))
        .child(form_row("wizard.model", model_menu()))
        .child(form_row(
            "wizard.node",
            styled_modal_input(
                || draft().with(|s| s.config.options.node_version.clone().unwrap_or_default()),
                |v| edit(|c| c.options.node_version = (!v.is_empty()).then(|| v.to_owned())),
                |_| submit(),
                "wizard.default_version",
            ),
        ));
    match draft().with_untracked(|s| s.config.template) {
        ProjectTemplateKind::NativeCpp => {
            let items = [11, 14, 17, 20, 23]
                .into_iter()
                .map(|level| {
                    menu_action(format!("C++{level}"), move || {
                        edit(|c| c.options.cpp_std = level)
                    })
                    .into_element()
                })
                .collect();
            fields = fields.child(form_row(
                "wizard.cpp_std",
                config_menu(
                    Lucide::Code,
                    || draft().with(|s| format!("C++{}", s.config.options.cpp_std).into()),
                    || px(220.),
                    items,
                ),
            ));
        }
        ProjectTemplateKind::CangjieInterop => {
            fields = fields.child(form_row(
                "wizard.cj_version",
                styled_modal_input(
                    || draft().with(|s| s.config.options.cangjie_version.clone()),
                    |v| edit(|c| c.options.cangjie_version = v.to_owned()),
                    |_| submit(),
                    "wizard.cj_version",
                ),
            ));
        }
        _ => {}
    }
    fields
}

fn dynamic_form_row(label: SharedString, input: impl IntoElement) -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_3()
        .child(
            text(label)
                .w(px(146.))
                .flex_shrink_0()
                .text_size(px(13.5))
                .text_color(|| theme().foreground),
        )
        .child(view().flex_1().min_w(px(0.)).child(input))
}

fn template_fields() -> impl IntoElement {
    dynamic(move || {
        let Some(view) = draft().with(selected_template) else {
            return Vec::new();
        };
        let locale = crate::store::ui_language().tag().to_owned();
        view.template
            .fields
            .into_iter()
            .map(|field| {
                let key = field.key.clone();
                let set_key = key.clone();
                let default = field.default.clone();
                let label: SharedString = field.localized_title(&locale).to_owned().into();
                let test_id = format!("wizard-plugin-field-{key}");
                let input = crate::controls::text_field()
                    .test_id(&test_id)
                    .w_full()
                    .value(move || {
                        draft().with(|s| {
                            s.template_values
                                .get(&key)
                                .cloned()
                                .unwrap_or_else(|| default.clone())
                        })
                    })
                    .on_change(move |value: &str| {
                        let set_key = set_key.clone();
                        draft().update(|s| {
                            s.template_values.insert(set_key.clone(), value.to_owned());
                            s.error = None;
                        });
                    })
                    .on_submit(|_: &str| submit());
                dynamic_form_row(label, input).into_element()
            })
            .collect()
    })
}

pub(super) fn form() -> impl IntoElement {
    let state = draft();
    let advanced_open = signal(false);
    let project = styled_modal_input(
        move || state.with(|s| s.config.project_name.clone()),
        move |name| {
            state.update(|s| {
                s.error = None;
                if s.bundle_linked {
                    let id: String = name
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    s.config.bundle_name = format!("com.example.{}", id.to_ascii_lowercase());
                }
                if s.config.options.directory_name.as_ref() == Some(&s.config.project_name) {
                    s.config.options.directory_name = None;
                    s.location = None;
                }
                s.config.project_name = name.into();
            })
        },
        |_| submit(),
        "modals.project_name",
    )
    .test_id("wizard-name")
    .auto_focus(true);
    let bundle = styled_modal_input(
        move || state.with(|s| s.config.bundle_name.clone()),
        move |v| {
            state.update(|s| {
                s.bundle_linked = false;
                s.config.bundle_name = v.into();
                s.error = None;
            })
        },
        |_| submit(),
        "modals.bundle_name",
    );
    let location = crate::controls::inline_input()
        .flex_1()
        .value(move || {
            state.with(|s| {
                s.location.clone().unwrap_or_else(|| {
                    open_deveco_core::path::display_path(
                        &s.config.parent_dir.join(&s.config.project_name),
                    )
                })
            })
        })
        .placeholder(tr_string("modals.location"))
        .on_change(set_location)
        .on_submit(|_: &str| submit());
    let browse = icon_button(
        Lucide::FolderOpen,
        tr("modals.browse"),
        || false,
        move || {
            open_folder_picker(
                nsh_core::t!("modals.location"),
                state.with_untracked(|s| s.config.parent_dir.display().to_string()),
                set_directory,
            );
        },
    );
    let summary = state.get_untracked();
    let cross = summary.config.options.arkui_x.is_some();
    let module = styled_modal_input(
        move || state.with(|s| s.config.options.module_name.clone()),
        move |v| edit(|c| c.options.module_name = v.to_owned()),
        |_| submit(),
        "wizard.module",
    );

    let fields = view()
        .w_full()
        .flex_col()
        .gap_3()
        .pb_3()
        .pr_3()
        .child(form_row("modals.project_name", project))
        .child(form_row("modals.bundle_name", bundle))
        .child(form_row(
            "modals.location",
            crate::controls::field_frame()
                .w_full()
                .child(location)
                .child(browse),
        ))
        .child(form_row("wizard.compatible", sdk_menu(false)))
        .child(form_row("wizard.module", module))
        .child(form_row("wizard.device", devices()))
        .child(template_fields());
    let fields = if cross {
        let fields = if summary.config.template == ProjectTemplateKind::NativeCpp {
            fields.child(form_row(
                "wizard.cpp_std",
                crate::controls::field_frame()
                    .w_full()
                    .child(text(tr("cross_wizard.cpp_default")).text_size(px(13.))),
            ))
        } else {
            fields
        };
        fields.child(cross::platforms())
    } else {
        fields
            .child(
                button()
                    .h(px(26.))
                    .px_1p5()
                    .rounded(px(4.))
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .hover(|s| s.bg(|| theme().accent))
                    .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                    .on_press(move || advanced_open.update(|v| *v = !*v))
                    .child(
                        when(
                            move || advanced_open.get(),
                            || lucide_icon(Lucide::ChevronDown, 14., || color(theme().foreground)),
                        )
                        .otherwise(|| {
                            lucide_icon(Lucide::ChevronRight, 14., || color(theme().foreground))
                        }),
                    )
                    .child(text(tr("wizard.advanced")).text_size(px(13.))),
            )
            .child(when(move || advanced_open.get(), advanced))
    };
    let fields = fields.child({
        when(
            move || state.with(|s| !s.missing.is_empty()),
            move || {
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        text(move || {
                            format!(
                                "{} {}",
                                nsh_core::t!("wizard.missing"),
                                state.with(|s| s.missing.join(", "))
                            )
                        })
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                    )
                    .child(when(
                        move || state.with(|s| s.missing.contains(&"SDK")),
                        || {
                            button()
                                .test_id("wizard-open-sdk-manager")
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.))
                                .hover(|s| s.bg(|| theme().accent))
                                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                                .on_press(store::open_sdk_settings)
                                .child(
                                    text(tr("menu.sdk_manager"))
                                        .text_size(px(12.))
                                        .text_color(|| theme().primary),
                                )
                        },
                    ))
            },
        )
    });
    let compact = signal(false);
    view()
        .on_layout(move |b: &Bounds<Points>| {
            compact.set(b.size.width.0 < 670. || b.size.height.0 < 305.)
        })
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_row()
        .gap_4()
        .child(
            view()
                .h_full()
                .flex_1()
                .min_w(px(0.))
                .flex_col()
                .child(scroll().w_full().flex_1().min_h(px(0.)).child(fields))
                .child(when(cross::requires_sdk, cross::sdk_hint))
                .child(
                    text(move || {
                        state.with(|s| {
                            s.error
                                .clone()
                                .or_else(|| s.issue().map(|key| nsh_core::t!(key)))
                                .unwrap_or_default()
                        })
                    })
                    .text_size(px(12.5))
                    .text_color(|| theme().destructive),
                ),
        )
        .child(
            view()
                .w(px(214.))
                .style_when(move || compact.get(), |s| s.hidden())
                .h_full()
                .flex_col()
                .items_center()
                .gap_2()
                .child(gallery::preview(
                    summary.config.template,
                    true,
                    cross,
                    summary
                        .selected
                        .greeting
                        .unwrap_or_else(|| match summary.config.template {
                            _ if cross => "Hello World".into(),
                            ProjectTemplateKind::EmptyAbility | ProjectTemplateKind::WebAbility => {
                                "Hello World".into()
                            }
                            _ => summary.selected.name.clone(),
                        }),
                ))
                .child(text(summary.selected.name).text_size(px(13.)).text_center()),
        )
}
