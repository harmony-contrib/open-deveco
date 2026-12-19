use nsh_base::{button, theme};
use nsh_core::prelude::*;

use super::{
    Draft, Kind, Step, ability_name, advance, change, draft,
    gallery::{self, Tile},
};
use crate::controls::{
    field_frame, labeled_checkbox, lucide_icon, menu_action, popup_menu, text_field,
};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::modals::dialogs::form_row;

pub(super) fn input(
    key: &'static str,
    focus: bool,
    value: fn(&Draft) -> &str,
    set: fn(&mut Draft, &str),
) -> View {
    form_row(
        key,
        text_field()
            .w_full()
            .test_id(key)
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
        .on_press(move || change(|d| d.entry = entry))
        .selected(selected)
        .flex_row()
        .items_center()
        .gap_1p5()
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
                    theme().primary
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
        [
            ("phone", "Phone"),
            ("tablet", "Tablet"),
            ("2in1", "2in1"),
            ("wearable", "Wearable"),
            ("tv", "TV"),
            ("car", "Car"),
        ]
        .map(|(v, name)| (v.to_owned(), name.to_owned()))
        .into()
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
    form_row(
        "run_config.module",
        popup_menu()
            .trigger(
                field_frame()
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
                        d.module.clone_from(&name)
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
            let path = module.root.join("src/main/ets").join(dir);
            let mut relative = path
                .strip_prefix(&project.root)
                .unwrap_or(&path)
                .to_path_buf();
            if !d.name.is_empty() {
                relative.push(format!("{}.ets", d.name));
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
        .child((tile == Tile::Empty).then(|| {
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
        .child(choices(false))
        .child(input(
            "scaffold.parent",
            false,
            |d| &d.directory,
            |d, v| d.directory = v.into(),
        ))
        .child(form_row("scaffold.location", path_preview()))
        .child(view().w_full().h(px(1.)).bg(|| theme().border))
        .child(choices(true))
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
        .child(input(
            "scaffold.directory",
            false,
            |d| &d.directory,
            |d, v| d.directory = v.into(),
        ))
        .child(ability.then(exported))
        .child(path_preview())
        .child(
            text(tr(match kind {
                Kind::Page => "scaffold.route_hint",
                Kind::Component => "scaffold.component_hint",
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
