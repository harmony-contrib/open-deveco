use super::*;
use crate::controls::{
    config_menu, menu_action, primary_button, scope_chip, secondary_button, secondary_icon_button,
};

#[derive(Clone)]
pub(super) struct Creation {
    column: bool,
    directory: PathBuf,
    name: String,
    value: String,
    anchor: ElementRef,
}

fn draft() -> Signal<Option<Creation>> {
    tabs::session()
        .map(|t| t.create)
        .unwrap_or_else(crate::projects::local)
}
pub(super) fn creating() -> bool {
    draft().with(Option::is_some)
}
pub(super) fn clear() {
    draft().set(None)
}
pub(super) fn cancel() {
    if busy() {
        return;
    }
    let creation = draft().get_untracked();
    clear();
    clear_feedback();
    if let Some(c) = creation {
        crate::projects::after_render(move || c.anchor.focus());
    }
}

fn disabled() -> bool {
    busy()
        || draft().with(|d| {
            d.as_ref().is_none_or(|c| {
                c.name.trim().is_empty()
                    || (!c.column
                        && c.value.trim().is_empty()
                        && state().with(|s| s.kind != "string"))
            })
        })
}

fn save() {
    if disabled() {
        return;
    }
    let Some(c) = draft().get_untracked() else {
        return;
    };
    let directory = c.directory;
    let (Some(root), kind) = state().with_untracked(|s| (s.root.clone(), s.kind.clone())) else {
        return;
    };
    let name = c.name.trim().to_owned();
    let service = app_services().project;
    if c.column {
        write_cell(None, true, move || {
            service.add_resource_qualifier(&root, &directory, &name)
        });
    } else if !dirty_target(&directory, "base", &kind, Some(&name), None) {
        let request = ResourceEdit {
            directory,
            kind,
            qualifier: "base".into(),
            name,
            expected: None,
            value: c.value,
        };
        write_cell(None, false, move || {
            service.upsert_resource(&root, &request)
        });
    }
}

fn switch(directory: Option<PathBuf>, kind: Option<&str>) {
    if locked() || kind.is_some_and(|k| supported_kind(k).is_none()) {
        return;
    }
    state().update(|s| {
        if let Some(d) = directory {
            s.directory = Some(d);
        }
        if let Some(k) = kind {
            s.kind = k.into();
        }
        s.table = None;
        s.message.clear();
        s.conflict = None;
        s.generation += 1;
        s.filter.clear();
    });
    reload()
}

fn directory_name(s: &MatrixState, p: &std::path::Path) -> SharedString {
    s.root
        .as_ref()
        .and_then(|root| p.strip_prefix(root).ok())
        .unwrap_or(p)
        .display()
        .to_string()
        .into()
}
fn picker() -> impl IntoElement {
    dynamic(|| {
        let dirs = state().with(|s| {
            s.directories
                .iter()
                .map(|d| {
                    let p = d.clone();
                    menu_action(directory_name(s, d), move || switch(Some(p.clone()), None))
                        .disabled(locked)
                        .into_element()
                })
                .collect()
        });
        config_menu(
            Lucide::Folder,
            || {
                state().with(|s| {
                    s.directory
                        .as_ref()
                        .map(|p| directory_name(s, p))
                        .unwrap_or_else(tr("lookup.target"))
                })
            },
            || px(310.),
            dirs,
        )
    })
}
pub(super) fn add(column: bool) -> impl IntoElement {
    let anchor = element_ref();
    let key = if column {
        "resource_tools.add_qualifier"
    } else {
        "resource_tools.add_key"
    };
    let strings = state().with_untracked(|s| s.strings.is_some());
    let begin = move || {
        if locked() {
            return;
        }
        let Some(directory) = state().with_untracked(|s| s.directory.clone()) else {
            return;
        };
        state().update(|s| {
            s.message.clear();
            s.conflict = None;
        });
        draft().set(Some(Creation {
            column,
            directory,
            name: if column && strings {
                "base".into()
            } else {
                String::new()
            },
            value: String::new(),
            anchor,
        }));
    };
    let icon = if column {
        Lucide::FolderPlus
    } else {
        Lucide::Plus
    };
    let trigger = if strings {
        icon_button(icon, tr(key), || false, begin)
    } else {
        secondary_icon_button(icon, tr(key), begin)
    };
    trigger
        .element_ref(&anchor)
        .test_id(if column {
            "resource-table.new-column"
        } else {
            "resource-table.new-key"
        })
        .disabled(|| locked() || state().with(|s| s.table.is_none()))
}

const GROUPS: [(&str, &[&str]); 6] = [
    (
        "resource_tools.mobile",
        &["mcc460", "mcc460_mnc00", "mcc310", "mcc250"],
    ),
    (
        "resource_tools.locale",
        &[
            "zh_CN", "zh_TW", "en_US", "ru_RU", "fr_FR", "de_DE", "ja_JP", "ko_KR", "es_ES",
        ],
    ),
    ("resource_tools.orientation", &["vertical", "horizontal"]),
    (
        "resource_tools.device",
        &["car", "tablet", "tv", "wearable", "phone", "2in1"],
    ),
    ("resource_tools.mode", &["dark", "light"]),
    (
        "resource_tools.density",
        &["sdpi", "mdpi", "ldpi", "xldpi", "xxldpi", "xxxldpi"],
    ),
];

fn group(part: &str) -> usize {
    if part.starts_with("mcc") {
        return 0;
    }
    GROUPS
        .iter()
        .position(|(_, choices)| choices.contains(&part))
        .unwrap_or(1)
}

fn combine(raw: &str, index: usize, choice: &str) -> String {
    let mut parts: Vec<_> = raw
        .trim()
        .split('-')
        .filter(|p| !p.is_empty() && group(p) != index)
        .collect();
    if !choice.is_empty() {
        parts.push(choice)
    }
    parts.sort_by_key(|p| group(p));
    parts.join("-")
}

fn qualifiers() -> View {
    let mut row = view().w_full().flex_row().flex_wrap().gap_1();
    for (index, (label, options)) in GROUPS.into_iter().enumerate() {
        let choices = options
            .iter()
            .copied()
            .chain([""])
            .map(|option| {
                let label = if option.is_empty() { "—" } else { option };
                menu_action(label, move || {
                    draft().update(|d| {
                        if let Some(c) = d {
                            c.name = combine(&c.name, index, option);
                        }
                    })
                })
                .disabled(busy)
                .into_element()
            })
            .collect();
        row = row.child(config_menu(
            Lucide::Plus,
            move || {
                draft().with(|d| {
                    d.as_ref()
                        .and_then(|c| {
                            c.name
                                .split('-')
                                .find(|part| !part.is_empty() && group(part) == index)
                        })
                        .map_or_else(tr(label), |s| SharedString::from(s.to_owned()))
                })
            },
            || px(120.),
            choices,
        ));
    }
    row
}

fn target_folder() -> Option<impl IntoElement> {
    let dirs = state().with_untracked(|s| {
        let directory = s.directory.as_ref()?;
        s.strings.as_ref()?;
        Some(
            s.directories
                .iter()
                .filter(|d| strings::module(d) == strings::module(directory))
                .cloned()
                .collect::<Vec<_>>(),
        )
    })?;
    let items = dirs
        .into_iter()
        .map(|p| {
            menu_action(strings::folder(&p), move || {
                clear_feedback();
                draft().update(|d| {
                    if let Some(c) = d {
                        c.directory = p.clone()
                    }
                })
            })
            .disabled(busy)
            .into_element()
        })
        .collect();
    Some(config_menu(
        Lucide::Folder,
        || {
            draft().with(|d| {
                d.as_ref()
                    .map(|c| SharedString::from(strings::folder(&c.directory)))
                    .unwrap_or_default()
            })
        },
        || px(240.),
        items,
    ))
}

pub(super) fn form() -> View {
    let column = draft().with_untracked(|c| c.as_ref().is_some_and(|c| c.column));
    let mut row = view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .gap_1()
        .items_center()
        .child(target_folder())
        .child(
            text_field()
                .test_id("resource-table.new-name")
                .auto_focus(true)
                .disabled(busy)
                .disabled_style(|s| s.opacity(0.5))
                .min_w(px(130.))
                .flex_1()
                .placeholder(tr_string(if column {
                    "lookup.qualifier"
                } else {
                    "lookup.name"
                }))
                .value(|| draft().with(|d| d.as_ref().map(|c| c.name.clone()).unwrap_or_default()))
                .on_change(|v: &str| {
                    draft().update(|d| {
                        if let Some(c) = d {
                            c.name = v.into()
                        }
                    })
                })
                .on_submit(|_: &str| save()),
        );
    if !column {
        row = row.child(
            text_field()
                .test_id("resource-table.new-value")
                .disabled(busy)
                .disabled_style(|s| s.opacity(0.5))
                .min_w(px(180.))
                .flex_1()
                .placeholder(tr_string("resource_tools.base_value"))
                .value(|| draft().with(|d| d.as_ref().map(|c| c.value.clone()).unwrap_or_default()))
                .on_change(|v: &str| {
                    draft().update(|d| {
                        if let Some(c) = d {
                            c.value = v.into()
                        }
                    })
                })
                .on_submit(|_: &str| save()),
        );
    }
    row = row
        .child(
            primary_button(tr("lookup.save"), save)
                .test_id("resource-table.create")
                .disabled(disabled),
        )
        .child(
            secondary_button(tr("modals.cancel"), cancel)
                .test_id("resource-table.cancel-create")
                .disabled(busy),
        );
    let mut content = view().w_full().flex_col().gap_1().child(row);
    if column {
        content = content.child(qualifiers());
    }
    content
}

pub(super) fn controls() -> View {
    let mut kinds = view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1();
    for kind in ResourceEdit::KINDS {
        kinds = kinds.child(
            scope_chip(
                kind,
                move || state().with(|s| s.kind == kind),
                move || switch(None, Some(kind)),
            )
            .test_id(&format!("resource-table.type:{kind}"))
            .disabled(locked),
        );
    }
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .px_3()
        .py_1()
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(picker())
                .child(add(false))
                .child(add(true)),
        )
        .child(kinds)
        .child(when(creating, form))
}

fn selected_part(index: usize) -> Option<String> {
    draft().with(|d| {
        d.as_ref().and_then(|c| {
            c.name
                .split('-')
                .find(|p| !p.is_empty() && *p != "base" && group(p) == index)
                .map(str::to_owned)
        })
    })
}

fn change_part(index: usize, part: &str) {
    draft().update(|d| {
        if let Some(c) = d {
            let name = combine(if c.name == "base" { "" } else { &c.name }, index, part);
            c.name = if name.is_empty() { "base".into() } else { name };
        }
    })
}

fn qualifier_lists() -> View {
    let source = signal(None::<usize>);
    let selected = signal(None::<usize>);
    let mut left = view()
        .flex_1()
        .min_w(px(0.))
        .flex_col()
        .gap_1()
        .child(text(tr("string_editor.available")).text_size(px(13.)));
    let mut right = view()
        .flex_1()
        .min_w(px(0.))
        .flex_col()
        .gap_1()
        .child(text(tr("string_editor.selected")).text_size(px(13.)))
        .child(when(
            || {
                draft().with(|d| {
                    d.as_ref()
                        .is_some_and(|c| c.name == "base" || c.name.is_empty())
                })
            },
            || {
                text(tr("string_editor.empty"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground)
            },
        ));
    for (index, (label, options)) in GROUPS.into_iter().enumerate() {
        left = left.child(when(
            move || selected_part(index).is_none(),
            move || {
                scope_chip(
                    tr(label),
                    move || source.get() == Some(index),
                    move || {
                        source.set(Some(index));
                        selected.set(None);
                    },
                )
                .test_id(&format!("string-editor.group:{index}"))
                .disabled(busy)
            },
        ));
        right = right.child(when(
            move || selected_part(index).is_some(),
            move || {
                let items = options
                    .iter()
                    .copied()
                    .map(|part| {
                        menu_action(part, move || change_part(index, part))
                            .disabled(busy)
                            .into_element()
                    })
                    .collect();
                view()
                    .w_full()
                    .flex_row()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        scope_chip(
                            tr(label),
                            move || selected.get() == Some(index),
                            move || {
                                selected.set(Some(index));
                                source.set(None);
                            },
                        )
                        .disabled(busy),
                    )
                    .child(config_menu(
                        Lucide::ListFilter,
                        move || selected_part(index).unwrap_or_default().into(),
                        || px(170.),
                        items,
                    ))
            },
        ));
    }
    view()
        .w_full()
        .flex_row()
        .gap_2()
        .child(left)
        .child(
            view()
                .flex_col()
                .justify_center()
                .gap_2()
                .child(
                    icon_button(
                        Lucide::ChevronRight,
                        tr("resource_tools.add_qualifier"),
                        || false,
                        move || {
                            if let Some(i) = source.get() {
                                change_part(i, GROUPS[i].1[0]);
                                source.set(None);
                                selected.set(Some(i));
                            }
                        },
                    )
                    .test_id("string-editor.add-group")
                    .disabled(move || {
                        busy() || source.get().is_none_or(|i| selected_part(i).is_some())
                    }),
                )
                .child(
                    icon_button(
                        Lucide::ChevronLeft,
                        tr("tree_menu.delete"),
                        || false,
                        move || {
                            if let Some(i) = selected.get() {
                                change_part(i, "");
                                selected.set(None);
                                source.set(Some(i));
                            }
                        },
                    )
                    .test_id("string-editor.remove-group")
                    .disabled(move || {
                        busy() || selected.get().is_none_or(|i| selected_part(i).is_none())
                    }),
                ),
        )
        .child(right)
}

pub(super) fn string_form() -> View {
    let owner = tabs::owner();
    crate::modals::dismiss_on_escape(move || owner.run(cancel));
    let column = draft().with_untracked(|d| d.as_ref().is_some_and(|c| c.column));
    let title = tr(if column {
        "string_editor.column"
    } else {
        "string_editor.new"
    });
    let row = |key| {
        view()
            .w_full()
            .flex_row()
            .items_center()
            .gap_2()
            .child(text(tr(key)).w(px(135.)).text_size(px(13.)))
    };
    let mut fields = view().w_full().flex_col().gap_2().child(
        row(if column {
            "string_editor.directory"
        } else {
            "string_editor.name"
        })
        .child(
            text_field()
                .test_id("resource-table.new-name")
                .auto_focus(true)
                .disabled(busy)
                .disabled_style(|s| s.opacity(0.5))
                .flex_1()
                .value(|| draft().with(|d| d.as_ref().map(|c| c.name.clone()).unwrap_or_default()))
                .on_change(|v: &str| {
                    draft().update(|d| {
                        if let Some(c) = d {
                            c.name = v.into()
                        }
                    })
                })
                .on_submit(|_: &str| save()),
        ),
    );
    if !column {
        fields = fields.child(
            row("lookup.value").child(
                text_field()
                    .test_id("resource-table.new-value")
                    .disabled(busy)
                    .disabled_style(|s| s.opacity(0.5))
                    .flex_1()
                    .value(|| {
                        draft().with(|d| d.as_ref().map(|c| c.value.clone()).unwrap_or_default())
                    })
                    .on_change(|v: &str| {
                        draft().update(|d| {
                            if let Some(c) = d {
                                c.value = v.into()
                            }
                        })
                    })
                    .on_submit(|_: &str| save()),
            ),
        );
    }
    fields = fields.child(
        row(if column {
            "string_editor.source"
        } else {
            "string_editor.folder"
        })
        .child(target_folder()),
    );
    if column {
        fields = fields.child(qualifier_lists());
    }
    let height = if column { 465. } else { 305. };
    crate::controls::modal_backdrop(
        title,
        crate::controls::modal_shell(if column { 760. } else { 550. })
            .h(px(height))
            .text_color(|| theme().foreground)
            .child(text(title).font_weight(FontWeight::SEMIBOLD))
            .child(scroll().w_full().flex_1().min_h(px(0.)).child(fields))
            .child(when(
                move || {
                    !column
                        && draft().with(|d| d.as_ref().is_some_and(|c| c.name.trim().is_empty()))
                },
                || {
                    text(tr("string_editor.required"))
                        .text_size(px(12.))
                        .text_color(|| theme().destructive)
                },
            ))
            .child(conflict_banner())
            .child(error_banner())
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(
                        secondary_button(tr("modals.cancel"), move || owner.run(cancel))
                            .test_id("resource-table.cancel-create")
                            .disabled(busy),
                    )
                    .child(
                        primary_button(tr("modals.ok"), move || owner.run(save))
                            .test_id("resource-table.create")
                            .disabled(disabled),
                    ),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::combine;
    #[test]
    fn qualifier_controls_follow_directory_order_and_replace_a_group() {
        assert_eq!(
            combine("phone-dark-sdpi", 1, "zh_Hans_CN"),
            "zh_Hans_CN-phone-dark-sdpi"
        );
        assert_eq!(combine("zh_CN-dark", 4, "light"), "zh_CN-light");
        assert_eq!(
            combine("zh_CN-horizontal-tablet-dark", 3, ""),
            "zh_CN-horizontal-dark"
        );
        assert_eq!(combine("phone", 0, "mcc460_mnc00"), "mcc460_mnc00-phone");
    }
}
