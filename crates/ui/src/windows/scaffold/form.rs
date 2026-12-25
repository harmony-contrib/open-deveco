use nsh_base::{button, theme};
use nsh_core::prelude::*;

use super::{
    Draft, Extension, Kind, Mode, Step, ability_name, advance, change, draft,
    gallery::{self, Tile},
};
use crate::controls::{
    labeled_checkbox, lucide_icon, menu_action, popup_menu, select_trigger, text_field,
};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::modals::dialogs::form_row;

fn directory_input(key: &'static str) -> View {
    let browse = move || {
        let Some(base) = draft().with_untracked(Draft::directory_root) else {
            return;
        };
        let title = nsh_core::t!(key);
        let confirm = nsh_core::t!("interaction.pick_confirm_label");
        spawn(async move {
            let dialog = nsh_core::file_dialog::OpenDialog::folders()
                .title(title)
                .button_label(confirm)
                .directory(base.clone());
            match pick_paths(dialog).await {
                Ok(Some(paths)) => {
                    if let Some(path) = paths.first() {
                        change(|d| d.choose_directory(&base, path));
                    }
                }
                Ok(None) => {}
                Err(error) => change(|d| d.error = error),
            }
        });
    };
    form_row(
        key,
        view()
            .w_full()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                validated_field(key)
                    .flex_1()
                    .h(px(28.))
                    .value(|| draft().with(|d| d.directory.clone()))
                    .on_change(|v: &str| change(|d| d.directory = v.into()))
                    .on_submit(|_: &str| advance()),
            )
            .child(
                crate::controls::icon_button(
                    Lucide::FolderOpen,
                    tr("modals.browse"),
                    || false,
                    browse,
                )
                .test_id(&format!("{key}-browse"))
                .disabled(|| draft().with(|d| d.busy || d.directory_root().is_none())),
            ),
    )
}

fn validated_field(key: &'static str) -> nsh_base::Input {
    let invalid = move || draft().with(|d| d.field_invalid(key));
    text_field()
        .test_id(key)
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

pub(super) fn input(
    key: &'static str,
    focus: bool,
    value: fn(&Draft) -> &str,
    set: fn(&mut Draft, &str),
) -> View {
    form_row(
        key,
        validated_field(key)
            .w_full()
            .h(px(28.))
            .auto_focus(focus)
            .value(move || draft().with(|d| value(d).to_owned()))
            .on_change(move |v: &str| change(|d| set(d, v)))
            .on_submit(|_: &str| advance()),
    )
}

fn entry_option(entry: bool) -> impl IntoElement {
    let selected = move || draft().with(|d| d.entry == entry);
    button()
        .on_press(move || {
            change(|d| {
                if d.entry != entry {
                    d.entry = entry;
                    d.reset_devices();
                }
            })
        })
        .selected(selected)
        .h(px(26.))
        .px_1p5()
        .rounded(px(4.))
        .flex_row()
        .items_center()
        .gap_1p5()
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(lucide_icon(
            move || {
                if selected() {
                    Lucide::CircleDot
                } else {
                    Lucide::Circle
                }
            },
            16.,
            move || {
                color(if selected() {
                    crate::theme::link()
                } else {
                    theme().muted_foreground
                })
            },
        ))
        .child(
            text(if entry { "entry" } else { "feature" })
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        )
}

fn choices(products: bool) -> View {
    let options = if products {
        draft().with_untracked(|d| {
            d.project
                .iter()
                .flat_map(|p| p.products.iter().map(|p| (p.name.clone(), p.name.clone())))
                .collect::<Vec<_>>()
        })
    } else {
        draft().with_untracked(|d| {
            super::DEVICE_TYPES
                .into_iter()
                .filter(|(key, _)| d.device_available(key))
                .map(|(key, label)| (key.to_owned(), label.to_owned()))
                .collect()
        })
    };
    let mut row = view()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap_3()
        .w_full();
    for (value, label) in options {
        let id = value.clone();
        let checked = move || {
            draft().with(|d| {
                if products {
                    d.products.contains(&id)
                } else {
                    d.devices.contains(&id)
                }
            })
        };
        row = row.child(labeled_checkbox(
            move || label.clone().into(),
            checked,
            move |b| {
                change(|d| {
                    let list = if products {
                        &mut d.products
                    } else {
                        &mut d.devices
                    };
                    list.retain(|item| item != &value);
                    if b {
                        list.push(value.clone());
                    }
                    if products && d.devices.iter().any(|key| !d.device_available(key)) {
                        d.reset_devices();
                    }
                })
            },
        ));
    }
    form_row(
        if products {
            "run_config.product"
        } else {
            "scaffold.device"
        },
        row,
    )
}

pub(super) fn module_picker() -> View {
    let modules = draft().with_untracked(|d| {
        d.project
            .iter()
            .flat_map(|p| p.modules.iter())
            .filter(|m| d.kind.can_use(m.kind))
            .map(|m| m.name.clone())
            .collect::<Vec<_>>()
    });
    if modules.is_empty()
        || modules.len() == 1
            && draft().with_untracked(|d| d.kind.is_widget() && !d.module.is_empty())
    {
        return form_row(
            "run_config.module",
            text_field()
                .w_full()
                .disabled(true)
                .test_id("scaffold-module-picker")
                .value(|| draft().with(|d| d.module.clone()))
                .placeholder(crate::i18n::tr_string("scaffold.no_module")),
        );
    }
    form_row(
        "run_config.module",
        popup_menu()
            .trigger(
                select_trigger()
                    .w_full()
                    .h(px(28.))
                    .test_id("scaffold-module-picker")
                    .child(
                        text(|| draft().with(|d| d.module.clone()))
                            .flex_1()
                            .truncate()
                            .text_size(px(13.)),
                    )
                    .child(lucide_icon(Lucide::ChevronDown, 14., || {
                        color(theme().muted_foreground)
                    })),
            )
            .children(modules.into_iter().map(|name| {
                menu_action(name.clone(), move || {
                    change(|d| {
                        if d.kind.is_widget()
                            && d.ability_name == ability_name(&format!("{}Form", d.module))
                        {
                            d.ability_name = ability_name(&format!("{name}Form"));
                        }
                        d.select_module(&name)
                    })
                })
                .into_element()
            })),
    )
}

fn path_preview() -> impl IntoElement {
    text(|| {
        draft().with(|d| {
            let dir = std::path::Path::new(&d.directory);
            if d.kind == Kind::Module {
                return dir
                    .join(&d.name)
                    .to_string_lossy()
                    .replace(std::path::MAIN_SEPARATOR, "/");
            }
            let Some(project) = &d.project else {
                return String::new();
            };
            let Some(module) = project.modules.iter().find(|m| m.name == d.module) else {
                return String::new();
            };
            if d.kind == Kind::Napi {
                let path = module.root.join("src/main/cpp/napi_init.cpp");
                return path
                    .strip_prefix(&project.root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace(std::path::MAIN_SEPARATOR, "/");
            }
            let path = module.root.join("src/main/ets").join(dir);
            let mut relative = path
                .strip_prefix(&project.root)
                .unwrap_or(&path)
                .to_path_buf();
            if !d.name.is_empty() {
                if d.kind == Kind::Intent {
                    relative.push(&d.name);
                    relative.push("IntentExecutorImpl.ets");
                } else {
                    relative.push(format!("{}.ets", d.name));
                }
            }
            relative
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/")
        })
    })
    .text_size(px(12.))
    .text_color(|| theme().muted_foreground)
    .w_full()
    .truncate()
}

fn exported() -> View {
    form_row(
        "scaffold.exported",
        nsh_base::switch()
            .checked(|| draft().with(|d| d.exported))
            .accessibility_label(tr("scaffold.external"))
            .on_change(|b: &bool| change(|d| d.exported = *b))
            .flex_row()
            .items_center()
            .gap_2()
            .track_class("w-9 h-5 rounded-full bg-input checked:bg-primary p-0.5")
            .thumb_class("w-4 h-4 rounded-full bg-white checked:translate-x-4")
            .child(
                text(tr("scaffold.external"))
                    .text_size(px(13.))
                    .text_color(|| theme().foreground),
            ),
    )
}

fn module(tile: Tile) -> impl IntoElement {
    let assignment = computed(|| draft().with(|d| (d.entry, d.products.clone())));
    let fields = view()
        .flex_col()
        .gap_3()
        .min_w(px(0.))
        .flex_1()
        .child(input(
            "scaffold.module_name",
            true,
            |d| &d.name,
            |d, v| {
                if d.ability_name == ability_name(&d.name) {
                    d.ability_name = ability_name(v);
                }
                d.name = v.into();
            },
        ))
        .child(matches!(tile, Tile::Empty | Tile::Native).then(|| {
            form_row(
                "scaffold.type",
                view()
                    .flex_row()
                    .gap_4()
                    .items_center()
                    .child(entry_option(false))
                    .child(entry_option(true)),
            )
        }))
        .child(dynamic(move || {
            assignment.get();
            choices(false)
        }))
        .child(matches!(tile, Tile::Shared | Tile::Static).then(|| {
            labeled_checkbox(
                tr("project_wizard.enable_native"),
                || draft().with(|d| d.native),
                |native| change(|d| d.native = native),
            )
        }))
        .child(when(
            move || tile == Tile::Native || draft().with(|d| d.native),
            || {
                picker(
                    "wizard.cpp_std",
                    [0u8, 11, 14],
                    |n| {
                        if n == 0 {
                            tr("cross_wizard.cpp_default")()
                        } else {
                            format!("C++{n}").into()
                        }
                    },
                    |d| d.cpp_std,
                    |d, level| d.cpp_std = level,
                )
            },
        ))
        .child(directory_input("scaffold.parent"))
        .child(form_row("scaffold.location", path_preview()))
        .child(view().w_full().h(px(1.)).bg(|| theme().border))
        .child(
            draft()
                .with_untracked(|d| d.project.as_ref().is_some_and(|p| !p.products.is_empty()))
                .then(|| choices(true)),
        )
        .child(input(
            "run_config.target",
            false,
            |d| &d.target,
            |d, v| d.target = v.into(),
        ));
    view().w_full().flex_row().gap_6().child(fields).child(
        view()
            .flex_col()
            .items_center()
            .gap_3()
            .flex_shrink_0()
            .child(gallery::preview(tile, true))
            .child(text(tr(tile.title())).text_size(px(13.))),
    )
}

fn picker<T: Copy + 'static, const N: usize>(
    key: &'static str,
    options: [T; N],
    label: fn(T) -> SharedString,
    selected: fn(&Draft) -> T,
    set: fn(&mut Draft, T),
) -> View {
    form_row(
        key,
        popup_menu()
            .trigger(
                select_trigger()
                    .w_full()
                    .h(px(28.))
                    .test_id(key)
                    .child(
                        text(move || draft().with(|d| label(selected(d))))
                            .flex_1()
                            .truncate()
                            .text_size(px(13.)),
                    )
                    .child(lucide_icon(Lucide::ChevronDown, 14., || {
                        color(theme().muted_foreground)
                    })),
            )
            .children(options.into_iter().map(|item| {
                menu_action(move || label(item), move || change(|d| set(d, item))).into_element()
            })),
    )
}

fn stage(kind: Kind) -> View {
    let single = draft().with_untracked(|d| {
        !d.module.is_empty()
            && d.project
                .iter()
                .flat_map(|p| &p.modules)
                .filter(|m| kind.can_use(m.kind))
                .count()
                == 1
    });
    let mut form = view()
        .w_full()
        .flex_col()
        .gap_3()
        .child((!single).then(module_picker));
    if kind == Kind::Extension {
        let allowed = draft().with_untracked(|d| {
            d.project
                .iter()
                .flat_map(|p| &p.modules)
                .find(|m| m.name == d.module)
                .map(|m| Extension::for_module(m.kind))
                .unwrap_or_else(|| Extension::ALL.to_vec())
        });
        let mut extension_picker = picker(
            "scaffold.type",
            Extension::ALL,
            |v| v.class_name().into(),
            |d| d.extension,
            Draft::select_extension,
        );
        // The picker shows only extensions valid for the selected module.
        if allowed.len() != Extension::ALL.len() {
            extension_picker = form_row(
                "scaffold.type",
                popup_menu()
                    .trigger(
                        select_trigger()
                            .w_full()
                            .h(px(28.))
                            .test_id("scaffold.type")
                            .child(
                                text(move || {
                                    SharedString::from(draft().with(|d| d.extension.class_name()))
                                })
                                .flex_1()
                                .truncate()
                                .text_size(px(13.)),
                            )
                            .child(lucide_icon(Lucide::ChevronDown, 14., || {
                                color(theme().muted_foreground)
                            })),
                    )
                    .children(allowed.into_iter().map(|item| {
                        menu_action(item.class_name(), move || {
                            change(|d| d.select_extension(item))
                        })
                        .into_element()
                    })),
            );
        }
        form = form.child(extension_picker);
    }
    form = form.child(input(
        match kind {
            Kind::Worker => "scaffold.worker_name",
            Kind::Intent => "scaffold.intent_name",
            Kind::Startup => "scaffold.task_name",
            Kind::Napi => "new_menu.napi_name",
            Kind::AvSession => "new_menu.avsession_name",
            _ => "scaffold.ability_name",
        },
        true,
        |d| &d.name,
        |d, v| d.name = v.into(),
    ));
    form = match kind {
        Kind::Worker => form,
        Kind::Extension => form
            .child(directory_input("scaffold.directory"))
            .child(exported())
            .child(when(
                || {
                    draft()
                        .with(|d| matches!(d.extension, Extension::DataShare | Extension::Service))
                },
                || {
                    text(tr("scaffold.system_sdk"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                },
            )),
        Kind::Startup => form
            .child(picker(
                "project_wizard.run_on",
                [false, true],
                |pool| {
                    if pool {
                        tr("project_wizard.task_pool")()
                    } else {
                        tr("project_wizard.main_thread")()
                    }
                },
                |d| d.task_pool,
                |d, b| d.task_pool = b,
            ))
            .child(input(
                "project_wizard.dependencies",
                false,
                |d| &d.dependencies,
                |d, v| d.dependencies = v.into(),
            ))
            .child(labeled_checkbox(
                tr("scaffold.wait_main"),
                || draft().with(|d| d.wait),
                |v| change(|d| d.wait = v),
            ))
            .child(labeled_checkbox(
                tr("scaffold.manual_start"),
                || draft().with(|d| d.exclude),
                |v| change(|d| d.exclude = v),
            )),
        Kind::Intent => form
            .child(input(
                "scaffold.domain",
                false,
                |d| &d.domain,
                |d, v| d.domain = v.into(),
            ))
            .child(input(
                "scaffold.version",
                false,
                |d| &d.version,
                |d, v| d.version = v.into(),
            ))
            .child(picker(
                "scaffold.mode",
                [
                    Mode::Foreground,
                    Mode::Background,
                    Mode::UiExtension,
                    Mode::ServiceExtension,
                ],
                |m| match m {
                    Mode::Foreground => tr("scaffold.foreground")(),
                    Mode::Background => tr("scaffold.background")(),
                    Mode::UiExtension => "UIExtensionAbility".into(),
                    Mode::ServiceExtension => "ServiceExtensionAbility".into(),
                },
                |d| d.mode,
                |d, v| d.mode = v,
            ))
            .child(input(
                "scaffold.bound_ability",
                false,
                |d| &d.ability_name,
                |d, v| d.ability_name = v.into(),
            ))
            .child(input(
                "scaffold.inputs",
                false,
                |d| &d.inputs,
                |d, v| d.inputs = v.into(),
            ))
            .child(input(
                "scaffold.outputs",
                false,
                |d| &d.outputs,
                |d, v| d.outputs = v.into(),
            )),
        Kind::Napi => form,
        Kind::AvSession => form.child(directory_input("scaffold.directory")),
        _ => unreachable!(),
    };
    form.child(form_row("scaffold.location", path_preview()))
}

fn source(kind: Kind) -> impl IntoElement {
    let ability = matches!(kind, Kind::Form | Kind::Ability);
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(module_picker())
        .child(input(
            if ability {
                "scaffold.ability_name"
            } else {
                "run_config.name"
            },
            true,
            |d| &d.name,
            |d, v| d.name = v.into(),
        ))
        .child(directory_input("scaffold.directory"))
        .child(ability.then(exported))
        .child(
            matches!(
                kind,
                Kind::Page
                    | Kind::Navigation
                    | Kind::SharedPage
                    | Kind::PagePackage
                    | Kind::MapPage
                    | Kind::PaymentPage
                    | Kind::IapPage
                    | Kind::Ability
                    | Kind::AbilityStage
            )
            .then(|| form_row("project_wizard.language", text("ArkTS").text_size(px(13.)))),
        )
        .child(path_preview())
        .child(
            text(tr(match kind {
                Kind::Page
                | Kind::SharedPage
                | Kind::MapPage
                | Kind::PaymentPage
                | Kind::IapPage => "scaffold.route_hint",
                Kind::Navigation => "project_wizard.navigation_hint",
                Kind::AbilityStage => "project_wizard.ability_stage_hint",
                Kind::Component | Kind::PagePackage => "scaffold.component_hint",
                Kind::Form => "scaffold.form_hint",
                _ => "scaffold.ability_hint",
            }))
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground),
        )
}

pub(super) fn fields(step: Step) -> impl IntoElement {
    let (tile, kind) = draft().with_untracked(|d| (d.template, d.kind));
    let body = match step {
        Step::Source if kind.stage() => stage(kind).into_element(),
        Step::Source => source(kind).into_element(),
        Step::Module => module(tile).into_element(),
        Step::Ability => view()
            .w_full()
            .flex_col()
            .gap_3()
            .child(input(
                "scaffold.ability_name",
                true,
                |d| &d.ability_name,
                |d, v| d.ability_name = v.into(),
            ))
            .child(exported())
            .into_element(),
        Step::Template => unreachable!(),
    };
    scroll()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .child(view().w_full().py_1().child(body))
}
