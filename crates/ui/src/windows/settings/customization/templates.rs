use super::*;
use open_deveco_core::model::{
    FileTemplateInclude, LiveTemplateVariable, effective_template_variables,
    expand_file_template_includes, rename_template_variables, unique_live_template_abbreviation,
    valid_file_template_scheme_name, valid_template_variable_name,
};

#[derive(Clone, Default, PartialEq, Eq)]
struct VariableRow {
    original: String,
    name: String,
    default: String,
}

fn variable_issue(rows: &[VariableRow]) -> Option<&'static str> {
    let mut seen = std::collections::HashSet::new();
    for row in rows {
        if row.name.trim() != row.name
            || !valid_template_variable_name(&row.name)
            || !seen.insert(row.name.as_str())
        {
            return Some("customization.bad_variable");
        }
    }
    None
}

fn key(value: Option<ExpansionKey>) -> SharedString {
    match value {
        None => tr("navigation.default")(),
        Some(ExpansionKey::Tab) => "Tab".into(),
        Some(ExpansionKey::Space) => tr("customization.space")(),
        Some(ExpansionKey::Enter) => "Enter".into(),
    }
}
const KEYS: [ExpansionKey; 3] = [ExpansionKey::Space, ExpansionKey::Tab, ExpansionKey::Enter];

fn add_menu(template: impl Fn() + 'static, group: impl Fn() + 'static) -> impl IntoElement {
    let label = tr("customization.create");
    let first_item = element_ref();
    let opened = signal(false);
    effect(move || {
        if opened.get() {
            let item = first_item;
            nsh_core::element::after_render(move || item.focus());
        }
    });
    crate::controls::popup_menu_observing(move || opened.set(true), move || opened.set(false))
        .trigger(
            view()
                .test_id("template-add")
                .accessible(true)
                .label(label)
                .focusable(true)
                .cursor_pointer()
                .w(px(26.))
                .h(px(26.))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(move || theme().radius)
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(label))
                .child(lucide_icon(Lucide::Plus, 14.5, move || {
                    color(theme().sidebar_foreground)
                })),
        )
        .child(
            crate::controls::menu_action(tr("customization.live_template"), template)
                .element_ref(&first_item),
        )
        .child(crate::controls::menu_action(
            tr("customization.template_group"),
            group,
        ))
}

struct RestoreSpec<D> {
    label: &'static str,
    disabled: D,
    hint: Option<&'static str>,
}

fn toolbar<D: Fn() -> bool + Copy + 'static>(
    add: impl IntoElement,
    duplicate: impl Fn() + 'static,
    duplicate_disabled: impl Fn() -> bool + Copy + 'static,
    remove: impl Fn() + 'static,
    restore: impl Fn() + 'static,
    restore_spec: RestoreSpec<D>,
    empty: impl Fn() -> bool + Copy + 'static,
) -> View {
    let RestoreSpec {
        label,
        disabled,
        hint,
    } = restore_spec;
    let restore_button = icon_button(Lucide::RotateCcw, tr(label), || false, restore)
        .test_id("template-restore")
        .disabled(disabled);
    let restore_button = match hint {
        Some(hint) => restore_button
            .accessibility_description(tr(hint))
            .tooltip(hint_tooltip(tr(hint))),
        None => restore_button,
    };
    row()
        .child(add)
        .child(
            icon_button(Lucide::Trash, tr("customization.remove"), || false, remove)
                .test_id("template-remove")
                .disabled(empty),
        )
        .child(
            icon_button(
                Lucide::Copy,
                tr("customization.duplicate"),
                || false,
                duplicate,
            )
            .test_id("template-copy")
            .disabled(duplicate_disabled),
        )
        .child(restore_button)
}

#[derive(Clone, Copy)]
struct Live {
    selected: Signal<usize>,
    group: Signal<usize>,
}
impl Live {
    fn get(self) -> LiveTemplate {
        draft(|p| {
            p.live_templates
                .items
                .get(self.selected.get())
                .cloned()
                .unwrap_or_default()
        })
    }
    fn update(self, f: impl FnOnce(&mut LiveTemplate)) {
        edit(|p| {
            if let Some(item) = p
                .live_templates
                .items
                .get_mut(self.selected.get_untracked())
            {
                f(item);
            }
        });
    }
    fn insert(self, duplicate: bool) {
        let index = self.selected.get_untracked();
        let group_index = self.group.get_untracked();
        let selected = draft(|p| p.live_templates.items.get(index).cloned());
        let chosen_group = draft(|p| {
            p.live_templates
                .groups
                .get(group_index)
                .map(|group| group.name.clone())
        })
        .or_else(|| selected.as_ref().map(|item| item.group.clone()))
        .filter(|group| !group.is_empty())
        .or_else(|| {
            draft(|p| {
                p.live_templates
                    .groups
                    .first()
                    .map(|group| group.name.clone())
            })
        });
        let mut item = if duplicate {
            let mut item = selected.unwrap_or_default();
            let base = std::mem::take(&mut item.abbreviation);
            let contexts = item.contexts.clone();
            item.abbreviation = draft(|p| {
                unique_live_template_abbreviation(&base, &contexts, &p.live_templates.items)
            });
            item
        } else {
            LiveTemplate {
                group: chosen_group.unwrap_or_default(),
                ..Default::default()
            }
        };
        if item.group.is_empty() {
            let primary = item
                .contexts
                .iter()
                .map(String::as_str)
                .find(|context| *context != EVERYWHERE_CONTEXT)
                .unwrap_or("");
            item.group = open_deveco_core::model::default_group_name(primary);
        }
        let item_group = item.group.clone();
        edit(|p| {
            if !p
                .live_templates
                .groups
                .iter()
                .any(|group| group.name == item_group)
            {
                p.live_templates.groups.push(LiveTemplateGroup {
                    name: item_group.clone(),
                });
            }
            p.live_templates.items.push(item);
        });
        let index = draft(|p| p.live_templates.items.len().saturating_sub(1));
        let group = draft(|p| {
            p.live_templates
                .items
                .get(index)
                .and_then(|item| {
                    p.live_templates
                        .groups
                        .iter()
                        .position(|group| group.name == item.group)
                })
                .unwrap_or(0)
        });
        self.selected.set(index);
        self.group.set(group);
    }
    fn remove(self) {
        let i = self.selected.get_untracked();
        edit(|p| {
            if i < p.live_templates.items.len() {
                p.live_templates.items.remove(i);
            }
        });
        self.selected
            .set(i.min(draft(|p| p.live_templates.items.len().saturating_sub(1))));
    }
    fn restore(self) {
        edit(|p| p.live_templates.restore_missing_defaults());
    }
    fn select_group(self, index: usize) {
        self.group.set(index);
        let name = draft(|p| {
            p.live_templates
                .groups
                .get(index)
                .map(|group| group.name.clone())
        });
        let Some(name) = name else { return };
        let first = draft(|p| {
            p.live_templates
                .items
                .iter()
                .position(|item| item.group == name)
        });
        if let Some(first) = first {
            self.selected.set(first);
        }
    }
    fn list(self) -> impl IntoElement {
        let groups = computed(|| {
            draft(|p| {
                p.live_templates
                    .groups
                    .iter()
                    .enumerate()
                    .map(|(gi, group)| {
                        let indices = p
                            .live_templates
                            .items
                            .iter()
                            .enumerate()
                            .filter(|(_, item)| item.group == group.name)
                            .map(|(i, _)| i)
                            .collect::<Vec<_>>();
                        (gi, group.name.clone(), indices)
                    })
                    .collect::<Vec<_>>()
            })
        });
        dynamic(move || {
            let mut rows = view().w_full().flex_col();
            for (gi, name, indices) in groups.get() {
                let checked = move || {
                    let (total, enabled) = draft(|p| {
                        let group_name = p
                            .live_templates
                            .groups
                            .get(gi)
                            .map(|group| group.name.clone());
                        let matched = p
                            .live_templates
                            .items
                            .iter()
                            .filter(|item| group_name.as_deref() == Some(item.group.as_str()));
                        let mut total = 0usize;
                        let mut enabled = 0usize;
                        for item in matched {
                            total += 1;
                            if item.enabled {
                                enabled += 1;
                            }
                        }
                        (total, enabled)
                    });
                    if enabled == total {
                        nsh_core::Checked::True
                    } else if enabled == 0 {
                        nsh_core::Checked::False
                    } else {
                        nsh_core::Checked::Mixed
                    }
                };
                let label_name = name.clone();
                let header_name = name.clone();
                let checkbox = nsh_base::checkbox()
                    .checked(move || checked() == nsh_core::Checked::True)
                    .indeterminate(move || checked() == nsh_core::Checked::Mixed)
                    .accessibility_label(move || SharedString::from(label_name.clone()))
                    .accessibility_hint(tr("customization.enabled"))
                    .on_change(move |value: &bool| {
                        let value = *value;
                        edit(|p| {
                            let group_name = p
                                .live_templates
                                .groups
                                .get(gi)
                                .map(|group| group.name.clone());
                            if let Some(group_name) = group_name {
                                for item in p
                                    .live_templates
                                    .items
                                    .iter_mut()
                                    .filter(|item| item.group == group_name)
                                {
                                    item.enabled = value;
                                }
                            }
                        });
                    })
                    .flex_shrink_0()
                    .cursor_pointer()
                    .rounded(px(3.))
                    .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
                    .indicator_style(|s| {
                        s.size(px(16.))
                            .flex_shrink_0()
                            .rounded(px(3.))
                            .border_1()
                            .items_center()
                            .justify_center()
                    })
                    .indicator_class(concat!(
                        "border-input checked:bg-primary checked:border-primary ",
                        "indeterminate:bg-primary indeterminate:border-primary"
                    ))
                    .indicator(when(
                        move || checked() != nsh_core::Checked::False,
                        move || {
                            lucide_icon(
                                move || {
                                    if checked() == nsh_core::Checked::Mixed {
                                        Lucide::Minus
                                    } else {
                                        Lucide::Check
                                    }
                                },
                                13.,
                                || color(theme().primary_foreground),
                            )
                        },
                    ));
                let selected = move || self.group.get() == gi;
                rows = rows.child(
                    button()
                        .test_id(&format!("template-group-{gi}"))
                        .w_full()
                        .min_w(px(0.))
                        .h(px(26.))
                        .px_2()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .rounded(px(3.))
                        .bg(move || {
                            if selected() {
                                theme().sidebar_primary
                            } else {
                                AdaptiveColor::TRANSPARENT
                            }
                        })
                        .hover(|s| s.bg(|| theme().accent))
                        .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
                        .on_press(move || self.select_group(gi))
                        .child(checkbox)
                        .child(
                            text(move || SharedString::from(header_name.clone()))
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.5))
                                .text_color(move || {
                                    if selected() {
                                        theme().sidebar_primary_foreground
                                    } else {
                                        theme().foreground
                                    }
                                }),
                        ),
                );
                for i in indices {
                    rows = rows.child(view().pl_4().w_full().child(item(
                        format!("live-template-{i}"),
                        move || {
                            let t = draft(|p| p.live_templates.items.get(i).cloned())
                                .unwrap_or_default();
                            let label = if t.abbreviation.is_empty() {
                                nsh_core::t!("customization.untitled")
                            } else {
                                t.abbreviation
                            };
                            format!(
                                "{}  {}   {}",
                                if t.enabled { "✓" } else { "–" },
                                label,
                                t.description
                            )
                        },
                        move || self.selected.get() == i,
                        move || {
                            self.selected.set(i);
                            let group = draft(|p| {
                                p.live_templates
                                    .items
                                    .get(i)
                                    .and_then(|item| {
                                        p.live_templates
                                            .groups
                                            .iter()
                                            .position(|group| group.name == item.group)
                                    })
                                    .unwrap_or(self.group.get_untracked())
                            });
                            self.group.set(group);
                        },
                    )));
                }
            }
            rows
        })
    }
}

fn context_summary(template: &LiveTemplate) -> SharedString {
    if template.contexts.is_empty() {
        return tr("customization.no_contexts")();
    }
    if template.contexts.iter().any(|c| c == EVERYWHERE_CONTEXT) {
        return tr("customization.everywhere")();
    }
    let mut labels = template
        .contexts
        .iter()
        .map(|context| language(context).to_string())
        .collect::<Vec<_>>();
    labels.sort();
    labels.join(", ").into()
}
fn toggle_context(current: Live, context: &str) {
    current.update(|template| {
        if let Some(index) = template.contexts.iter().position(|c| c == context) {
            template.contexts.remove(index);
        } else if context == EVERYWHERE_CONTEXT {
            template.contexts = vec![EVERYWHERE_CONTEXT.to_owned()];
        } else {
            template.contexts.retain(|c| c != EVERYWHERE_CONTEXT);
            template.contexts.push(context.to_owned());
        }
    });
}
fn context_picker(current: Live) -> impl IntoElement {
    let summary = move || context_summary(&current.get());
    let trigger = view()
        .test_id("customization.context")
        .accessible(true)
        .label(move || {
            SharedString::from(format!("{}: {}", tr("customization.context")(), summary()))
        })
        .focusable(true)
        .cursor_pointer()
        .w(px(198.))
        .min_w(px(96.))
        .flex_shrink(1.)
        .min_h(px(27.))
        .py_1()
        .px_2()
        .flex_row()
        .items_center()
        .gap_1()
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().input)
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(
            text(summary)
                .min_w(px(0.))
                .flex_1()
                .truncate()
                .text_size(px(13.5))
                .line_height(LineHeight::Normal)
                .text_color(move || {
                    if current.get().contexts.is_empty() {
                        theme().muted_foreground
                    } else {
                        theme().foreground
                    }
                }),
        )
        .child(lucide_icon(Lucide::ChevronDown, 13., || {
            color(theme().muted_foreground)
        }));
    let mut menu = crate::controls::popup_menu().trigger(trigger);
    menu = menu.child(
        crate::controls::icon_menu_check_action(
            move || {
                current
                    .get()
                    .contexts
                    .iter()
                    .any(|c| c == EVERYWHERE_CONTEXT)
            },
            tr("customization.everywhere"),
            move || toggle_context(current, EVERYWHERE_CONTEXT),
        )
        .test_id("context-everywhere")
        .close_on_select(false),
    );
    menu = menu.child(crate::controls::menu_divider());
    for lang in languages() {
        let checked = lang.to_owned();
        let label = language(lang);
        menu = menu.child(
            crate::controls::icon_menu_check_action(
                move || current.get().contexts.iter().any(|c| c == &checked),
                label,
                move || toggle_context(current, lang),
            )
            .test_id(&format!("context-{lang}"))
            .close_on_select(false),
        );
    }
    menu
}

pub(super) fn live() -> impl IntoElement {
    let pages = use_context::<super::super::PageSelection>().unwrap_or_default();
    let current = Live {
        selected: pages.live,
        group: pages.live_group,
    };
    let count = computed(|| draft(|p| p.live_templates.items.len()));
    effect(move || {
        let len = count.get();
        if current.selected.get_untracked() >= len {
            current.selected.set(len.saturating_sub(1));
        }
    });
    let empty = || draft(|p| p.live_templates.items.is_empty());
    let focus_new = signal(false);
    let abbr_ref = element_ref();
    let group_open = signal(false);
    let group_name = signal(String::new());
    let group_attempted = signal(false);
    let vars_open = signal(false);
    let vars_rows = signal(Vec::<VariableRow>::new());
    let vars_attempted = signal(false);
    effect(move || {
        if focus_new.get() {
            focus_new.set(false);
            let abbr = abbr_ref;
            nsh_core::element::after_render(move || abbr.focus());
        }
    });
    let add_template = move || {
        current.insert(false);
        focus_new.set(true);
    };
    let duplicate_template = move || {
        current.insert(true);
        focus_new.set(true);
    };
    let add_group = move || {
        group_name.set(String::new());
        group_attempted.set(false);
        group_open.set(true);
    };
    let open_variables = move || {
        let template = current.get();
        let rows = effective_template_variables(&template.text, &template.variables)
            .into_iter()
            .map(|variable| VariableRow {
                original: variable.name.clone(),
                name: variable.name,
                default: variable.default,
            })
            .collect();
        vars_rows.set(rows);
        vars_attempted.set(false);
        vars_open.set(true);
    };
    let has_variables = move || {
        let template = current.get();
        !effective_template_variables(&template.text, &template.variables).is_empty()
    };
    column()
        .child(crate::theme::preference(
            "customization.default_expand",
            choices(
                "customization.default_expand",
                KEYS,
                |k| key(Some(k)),
                || draft(|p| p.live_templates.key),
                |k| edit(|p| p.live_templates.key = k),
            ),
        ))
        .child(toolbar(
            add_menu(add_template, add_group),
            duplicate_template,
            empty,
            move || current.remove(),
            move || current.restore(),
            RestoreSpec {
                label: "customization.restore_missing",
                disabled: move || draft(|p| p.live_templates.has_all_defaults()),
                hint: Some("customization.restore_hint"),
            },
            empty,
        ))
        .child(table(current.list(), 168.))
        .child(when(
            move || !empty(),
            move || {
                column()
                    .child(
                        row()
                            .child(option_checkbox(
                                "customization.enabled",
                                move || current.get().enabled,
                                move |v| current.update(|t| t.enabled = v),
                            ))
                            .child(text(tr("customization.context")).text_size(px(12.)))
                            .child(context_picker(current)),
                    )
                    .child(dynamic(move || {
                        let count = draft(|p| p.live_templates.groups.len());
                        row()
                            .child(text(tr("customization.group")).text_size(px(12.)))
                            .child(choices(
                                "customization.group",
                                0..count,
                                move |index| {
                                    SharedString::from(draft(|p| {
                                        p.live_templates
                                            .groups
                                            .get(index)
                                            .map(|group| group.name.clone())
                                            .unwrap_or_default()
                                    }))
                                },
                                move || {
                                    let group = current.get().group;
                                    draft(|p| {
                                        p.live_templates
                                            .groups
                                            .iter()
                                            .position(|item| item.name == group)
                                            .unwrap_or(0)
                                    })
                                },
                                move |index| {
                                    let name = draft(|p| {
                                        p.live_templates
                                            .groups
                                            .get(index)
                                            .map(|group| group.name.clone())
                                            .unwrap_or_default()
                                    });
                                    current.update(|t| t.group = name);
                                    current.group.set(index);
                                },
                            ))
                            .into_element()
                    }))
                    .child(field_with_ref(
                        "customization.abbreviation",
                        abbr_ref,
                        move || current.get().abbreviation,
                        move |v| current.update(|t| t.abbreviation = v),
                    ))
                    .child(field(
                        "customization.description",
                        move || current.get().description,
                        move |v| current.update(|t| t.description = v),
                    ))
                    .child(area(
                        "customization.template_text",
                        move || current.get().text,
                        move |v| {
                            current.update(|t| {
                                t.text = v;
                                t.variables = effective_template_variables(&t.text, &t.variables);
                            });
                        },
                    ))
                    .child(crate::theme::preference(
                        "customization.expand",
                        choices(
                            "customization.expand",
                            std::iter::once(None).chain(KEYS.map(Some)),
                            key,
                            move || current.get().key,
                            move |v| current.update(|t| t.key = v),
                        ),
                    ))
                    .child(
                        option_checkbox(
                            "customization.reformat_style",
                            move || current.get().reformat,
                            move |v| current.update(|t| t.reformat = v),
                        )
                        .test_id("customization.reformat"),
                    )
                    .child(
                        row()
                            .justify_between()
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(hint("customization.variables")),
                            )
                            .child(
                                secondary_button(
                                    tr("customization.edit_variables"),
                                    open_variables,
                                )
                                .test_id("template-edit-variables")
                                .disabled(move || !has_variables()),
                            ),
                    )
            },
        ))
        .child(tool_window(
            "settings-live-template-group",
            WindowKind::Dialog,
            (340., 190.),
            tr_string("customization.create_group_title"),
            move || group_open.get(),
            move |open| group_open.set(open),
            move || {
                let close = move || group_open.set(false);
                crate::modals::dismiss_on_escape(close);
                let issue = computed(move || {
                    let value = group_name.get();
                    let name = value.trim();
                    if name.is_empty()
                        || draft(|p| {
                            p.live_templates
                                .groups
                                .iter()
                                .any(|group| group.name.trim() == name)
                        })
                    {
                        return Some("customization.bad_group");
                    }
                    None
                });
                let valid = move || issue.get().is_none();
                let confirm = move || {
                    if issue.get_untracked().is_some() {
                        group_attempted.set(true);
                        return;
                    }
                    let name = group_name.get_untracked().trim().to_owned();
                    edit(|p| {
                        p.live_templates
                            .groups
                            .push(LiveTemplateGroup { name: name.clone() });
                    });
                    let index = draft(|p| {
                        p.live_templates
                            .groups
                            .iter()
                            .position(|group| group.name == name)
                            .unwrap_or(0)
                    });
                    current.group.set(index);
                    group_attempted.set(false);
                    group_open.set(false);
                };
                let dialog = nsh_core::element::desktop::current_window();
                let field = element_ref();
                let opened = std::cell::Cell::new(false);
                effect(move || {
                    if let Some(state) = dialog.state()
                        && state.visible
                        && !opened.replace(true)
                    {
                        if !state.focused {
                            dialog.focus();
                        }
                        nsh_core::element::after_render(move || field.focus());
                    }
                });
                let show_issue = move || {
                    (group_attempted.get() || !group_name.get().trim().is_empty())
                        && issue.get().is_some()
                };
                view()
                    .size_full()
                    .flex_col()
                    .bg(|| theme().background)
                    .child(window_title_bar(
                        Lucide::FolderPlus,
                        tr("customization.create_group_title"),
                        None,
                    ))
                    .child(
                        view()
                            .w_full()
                            .flex_1()
                            .min_h(px(0.))
                            .p_3()
                            .flex_col()
                            .gap_2()
                            .child(
                                text(tr("customization.group_hint"))
                                    .text_size(px(13.))
                                    .text_color(|| theme().foreground),
                            )
                            .child(
                                text_field()
                                    .test_id("customization.group_name")
                                    .element_ref(&field)
                                    .w_full()
                                    .auto_focus(true)
                                    .label(tr("customization.group_hint"))
                                    .value(move || group_name.get())
                                    .on_change(move |value: &str| group_name.set(value.to_owned()))
                                    .on_submit(move |_: &str| confirm()),
                            )
                            .child(when(show_issue, move || {
                                text(tr(issue.get().unwrap_or("customization.bad_group")))
                                    .test_id("customization.group_error")
                                    .text_size(px(12.))
                                    .text_color(|| theme().destructive)
                            }))
                            .child(
                                view()
                                    .w_full()
                                    .flex_row()
                                    .justify_end()
                                    .gap_2()
                                    .child(
                                        secondary_button(tr("modals.cancel"), close)
                                            .test_id("template-group-cancel")
                                            .min_w(px(72.)),
                                    )
                                    .child(
                                        primary_button(tr("modals.ok"), confirm)
                                            .test_id("template-group-ok")
                                            .disabled(move || !valid())
                                            .min_w(px(72.)),
                                    ),
                            ),
                    )
            },
        ))
        .child(tool_window(
            "settings-live-template-variables",
            WindowKind::Dialog,
            (600., 360.),
            tr_string("customization.edit_variables_title"),
            move || vars_open.get(),
            move |open| vars_open.set(open),
            move || {
                let close = move || {
                    vars_attempted.set(false);
                    vars_open.set(false);
                };
                crate::modals::dismiss_on_escape(close);
                let issue = computed(move || variable_issue(&vars_rows.get()));
                let count = computed(move || vars_rows.get().len());
                let confirm = move || {
                    let rows = vars_rows.get_untracked();
                    if variable_issue(&rows).is_some() {
                        vars_attempted.set(true);
                        return;
                    }
                    let renames: Vec<(String, String)> = rows
                        .iter()
                        .filter(|row| row.name != row.original)
                        .map(|row| (row.original.clone(), row.name.clone()))
                        .collect();
                    let variables: Vec<LiveTemplateVariable> = rows
                        .iter()
                        .map(|row| LiveTemplateVariable {
                            name: row.name.clone(),
                            default: row.default.clone(),
                        })
                        .collect();
                    current.update(|template| {
                        if !renames.is_empty() {
                            template.text = rename_template_variables(&template.text, &renames);
                        }
                        template.variables = variables;
                    });
                    close();
                };
                view()
                    .size_full()
                    .flex_col()
                    .bg(|| theme().background)
                    .child(window_title_bar(
                        Lucide::Pencil,
                        tr("customization.edit_variables_title"),
                        None,
                    ))
                    .child(
                        view()
                            .w_full()
                            .flex_1()
                            .min_h(px(0.))
                            .p_3()
                            .flex_col()
                            .gap_2()
                            .child(
                                view()
                                    .w_full()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        text(tr("customization.variable_order"))
                                            .w(px(22.))
                                            .text_size(px(12.)),
                                    )
                                    .child(view().w(px(52.)))
                                    .child(
                                        text(tr("customization.name"))
                                            .w(px(150.))
                                            .text_size(px(12.)),
                                    )
                                    .child(
                                        text(tr("customization.variable_default"))
                                            .flex_1()
                                            .text_size(px(12.)),
                                    ),
                            )
                            .child(scroll().w_full().flex_1().min_h(px(0.)).child(dynamic(
                                move || {
                                    let total = count.get();
                                    let mut list = view().w_full().flex_col().gap_1();
                                    for i in 0..total {
                                        let up_disabled = move || i == 0;
                                        let down_disabled =
                                            move || i + 1 >= vars_rows.with(|rows| rows.len());
                                        list = list.child(
                                            view()
                                                .w_full()
                                                .flex_row()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    text((i + 1).to_string())
                                                        .w(px(22.))
                                                        .text_size(px(12.))
                                                        .text_color(|| theme().muted_foreground),
                                                )
                                                .child(
                                                    icon_button(
                                                        Lucide::ArrowUp,
                                                        tr("customization.variable_up"),
                                                        || false,
                                                        move || {
                                                            vars_rows.update(|rows| {
                                                                if i > 0 && i < rows.len() {
                                                                    rows.swap(i - 1, i);
                                                                }
                                                            });
                                                        },
                                                    )
                                                    .test_id(&format!("variable-up-{i}"))
                                                    .disabled(up_disabled),
                                                )
                                                .child(
                                                    icon_button(
                                                        Lucide::ArrowDown,
                                                        tr("customization.variable_down"),
                                                        || false,
                                                        move || {
                                                            vars_rows.update(|rows| {
                                                                if i + 1 < rows.len() {
                                                                    rows.swap(i, i + 1);
                                                                }
                                                            });
                                                        },
                                                    )
                                                    .test_id(&format!("variable-down-{i}"))
                                                    .disabled(down_disabled),
                                                )
                                                .child(
                                                    text_field()
                                                        .test_id(&format!("variable-name-{i}"))
                                                        .w(px(150.))
                                                        .value(move || {
                                                            vars_rows.with(|rows| {
                                                                rows.get(i)
                                                                    .map(|row| row.name.clone())
                                                                    .unwrap_or_default()
                                                            })
                                                        })
                                                        .on_change(move |value: &str| {
                                                            vars_rows.update(|rows| {
                                                                if let Some(row) = rows.get_mut(i) {
                                                                    row.name = value.to_owned();
                                                                }
                                                            });
                                                        }),
                                                )
                                                .child(
                                                    text_field()
                                                        .test_id(&format!("variable-default-{i}"))
                                                        .flex_1()
                                                        .min_w(px(0.))
                                                        .placeholder(tr_string(
                                                            "customization.variable_default",
                                                        ))
                                                        .value(move || {
                                                            vars_rows.with(|rows| {
                                                                rows.get(i)
                                                                    .map(|row| row.default.clone())
                                                                    .unwrap_or_default()
                                                            })
                                                        })
                                                        .on_change(move |value: &str| {
                                                            vars_rows.update(|rows| {
                                                                if let Some(row) = rows.get_mut(i) {
                                                                    row.default = value.to_owned();
                                                                }
                                                            });
                                                        }),
                                                ),
                                        );
                                    }
                                    list
                                },
                            )))
                            .child(when(
                                move || issue.get().is_some(),
                                move || {
                                    text(tr(issue.get().unwrap_or("customization.bad_variable")))
                                        .test_id("variables-error")
                                        .w_full()
                                        .text_size(px(12.))
                                        .text_color(|| theme().destructive)
                                },
                            ))
                            .child(
                                view()
                                    .w_full()
                                    .flex_row()
                                    .justify_end()
                                    .gap_2()
                                    .child(
                                        secondary_button(tr("modals.cancel"), close)
                                            .test_id("variables-cancel")
                                            .min_w(px(72.)),
                                    )
                                    .child(
                                        primary_button(tr("modals.ok"), confirm)
                                            .test_id("variables-ok")
                                            .min_w(px(72.)),
                                    ),
                            ),
                    )
            },
        ))
}

const MAX_TEMPLATE_CHILDREN: usize = 31;
const MAX_EXTENSION_LEN: usize = 64;

/// Strip a trailing `-N` (N at least 2) produced by earlier child copies so
/// copying a copy advances the sequence instead of nesting suffixes.
fn file_extension_copy_base(extension: &str) -> &str {
    let trimmed = extension.trim();
    let Some(open) = trimmed.rfind('-') else {
        return trimmed;
    };
    if open == 0 {
        return trimmed;
    }
    let digits = &trimmed[open + 1..];
    if !digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && digits.parse::<u64>().is_ok_and(|number| number >= 2)
    {
        &trimmed[..open]
    } else {
        trimmed
    }
}

/// Keep only characters allowed in a file template extension and collapse or
/// trim dot separators so path fragments and invalid extensions cannot leak
/// into a duplicated child.
fn sanitize_extension_base(base: &str) -> String {
    let mut sanitized = String::new();
    for ch in base.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
            sanitized.push(ch);
        } else if ch == '.' {
            if !sanitized.is_empty() && !sanitized.ends_with('.') {
                sanitized.push(ch);
            }
        } else {
            sanitized.push('-');
        }
    }
    while sanitized.ends_with('.') {
        sanitized.pop();
    }
    if sanitized.is_empty() {
        "ext".to_owned()
    } else {
        sanitized
    }
}

/// Pick a valid extension for a copied child template that is unique among
/// the parent file and its children. Suffixes use `-2`, `-3`, ... and reuse the
/// lowest free number, matching parent template duplication.
fn available_child_extension<'a>(
    extension: &str,
    existing: impl IntoIterator<Item = &'a str>,
) -> String {
    let taken: std::collections::HashSet<String> = existing
        .into_iter()
        .map(|existing| existing.trim().to_lowercase())
        .collect();
    let base = sanitize_extension_base(file_extension_copy_base(extension));
    let mut suffix = 2u64;
    loop {
        let tail = format!("-{suffix}");
        let max_base = MAX_EXTENSION_LEN.saturating_sub(tail.len()).max(1);
        let mut candidate_base = base.clone();
        if candidate_base.len() > max_base {
            candidate_base.truncate(max_base);
            while candidate_base.ends_with('.') {
                candidate_base.pop();
            }
        }
        let candidate = format!("{candidate_base}{tail}");
        if store::valid_extension(&candidate) && !taken.contains(&candidate.to_lowercase()) {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

#[derive(Clone, Copy)]
struct File(Signal<usize>, Signal<Option<usize>>);
impl File {
    fn get(self) -> FileTemplate {
        draft(|p| {
            p.file_templates
                .items()
                .get(self.0.get())
                .cloned()
                .unwrap_or_default()
        })
    }
    fn file(self) -> TemplateFile {
        let t = self.get();
        self.1
            .get()
            .and_then(|i| t.children.get(i).cloned())
            .unwrap_or(t.file)
    }
    fn update(self, f: impl FnOnce(&mut FileTemplate)) {
        edit(|p| {
            if let Some(t) = p.file_templates.items_mut().get_mut(self.0.get_untracked()) {
                f(t);
            }
        });
    }
    fn update_file(self, f: impl FnOnce(&mut TemplateFile)) {
        self.update(|t| match self.1.get_untracked() {
            Some(i) => {
                if let Some(child) = t.children.get_mut(i) {
                    f(child);
                }
            }
            None => f(&mut t.file),
        });
    }
    fn select(self, index: usize, child: Option<usize>) {
        self.0.set(index);
        self.1.set(child);
    }
    fn insert(self) {
        edit(|p| {
            p.file_templates.items_mut().push(FileTemplate::default());
        });
        let len = draft(|p| p.file_templates.items().len());
        self.select(len.saturating_sub(1), None);
    }
    fn duplicate_child(self, child_index: usize) -> Option<usize> {
        let parent_index = self.0.get_untracked();
        let mut new_index = None;
        edit(|p| {
            let Some(template) = p.file_templates.items_mut().get_mut(parent_index) else {
                return;
            };
            if template.children.len() >= MAX_TEMPLATE_CHILDREN {
                return;
            }
            let Some(child) = template.children.get(child_index).cloned() else {
                return;
            };
            let mut copy = child;
            copy.extension = available_child_extension(
                &copy.extension,
                std::iter::once(template.file.extension.as_str()).chain(
                    template
                        .children
                        .iter()
                        .map(|child| child.extension.as_str()),
                ),
            );
            template.children.push(copy);
            new_index = template.children.len().checked_sub(1);
        });
        new_index
    }
    fn duplicate(self) {
        if let Some(child_index) = self.1.get_untracked() {
            if let Some(child_index) = self.duplicate_child(child_index) {
                self.select(self.0.get_untracked(), Some(child_index));
            }
            return;
        }
        let mut next = self.get();
        edit(|p| {
            let name = p.file_templates.available_duplicate_name(&next.name);
            next.name = name;
            p.file_templates.items_mut().push(next);
        });
        let len = draft(|p| p.file_templates.items().len());
        self.select(len.saturating_sub(1), None);
    }
    fn child(self) {
        self.update(|t| t.children.push(TemplateFile::default()));
        self.1.set(self.get().children.len().checked_sub(1));
    }
    fn remove(self) {
        if let Some(i) = self.1.get_untracked() {
            self.update(|t| {
                if i < t.children.len() {
                    t.children.remove(i);
                }
            });
            self.1.set(None);
        } else {
            let i = self.0.get_untracked();
            edit(|p| {
                let items = p.file_templates.items_mut();
                if i < items.len() {
                    items.remove(i);
                }
            });
            self.select(
                i.min(draft(|p| p.file_templates.items().len().saturating_sub(1))),
                None,
            );
        }
    }
    fn restore(self) {
        let name = self.get().name;
        edit(|p| {
            let items = p.file_templates.items_mut();
            for t in FileTemplates::default().items {
                if let Some(i) = items.iter().position(|item| item.name == t.name) {
                    if name == t.name {
                        items[i] = t;
                    }
                } else {
                    items.push(t);
                }
            }
        });
        self.1.set(None);
    }
    fn list(self) -> impl IntoElement {
        let counts = computed(|| {
            draft(|p| {
                p.file_templates
                    .items()
                    .iter()
                    .map(|t| t.children.len())
                    .collect::<Vec<_>>()
            })
        });
        dynamic(move || {
            let mut rows = view().w_full().flex_col();
            for (i, count) in counts.get().into_iter().enumerate() {
                rows = rows.child(item(
                    format!("file-template-{i}"),
                    move || {
                        draft(|p| {
                            p.file_templates
                                .items()
                                .get(i)
                                .map(|t| t.name.clone())
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| nsh_core::t!("customization.untitled"))
                        })
                    },
                    move || self.0.get() == i && self.1.get().is_none(),
                    move || self.select(i, None),
                ));
                for j in 0..count {
                    rows = rows.child(view().w_full().pl_4().child(item(
                        format!("file-template-{i}-child-{j}"),
                        move || {
                            draft(|p| {
                                p.file_templates
                                    .items()
                                    .get(i)
                                    .and_then(|t| t.children.get(j))
                                    .map(|f| format!("\u{24}{{NAME}}.{}", f.extension))
                                    .unwrap_or_default()
                            })
                        },
                        move || self.0.get() == i && self.1.get() == Some(j),
                        move || self.select(i, Some(j)),
                    )));
                }
            }
            rows
        })
    }
}
pub(super) fn files() -> impl IntoElement {
    let pages = use_context::<super::super::PageSelection>().unwrap_or_default();
    let current = File(pages.file, pages.child);
    let include_index = pages.include;
    let counts = computed(|| {
        draft(|p| {
            p.file_templates
                .items()
                .iter()
                .map(|t| t.children.len())
                .collect::<Vec<_>>()
        })
    });
    effect(move || {
        let counts = counts.get();
        let selected = current.0.get_untracked();
        if selected >= counts.len() {
            current.0.set(counts.len().saturating_sub(1));
            current.1.set(None);
        } else if let Some(child) = current.1.get_untracked()
            && child >= counts[selected]
        {
            current.1.set(None);
        }
    });
    let include_count = computed(|| draft(|p| p.file_templates.includes().len()));
    effect(move || {
        let count = include_count.get();
        if include_index.get_untracked() >= count {
            include_index.set(count.saturating_sub(1));
        }
    });
    let schemes = computed(|| {
        draft(|p| {
            let templates = &p.file_templates;
            (
                templates.active_scheme.clone(),
                templates
                    .schemes
                    .iter()
                    .map(|scheme| scheme.name.clone())
                    .collect::<Vec<_>>(),
            )
        })
    });
    let include_names = computed(|| {
        draft(|p| {
            p.file_templates
                .includes()
                .iter()
                .map(|include| include.name.clone())
                .collect::<Vec<_>>()
        })
    });
    let template_issue = computed(move || {
        let index = current.0.get();
        let child = current.1.get();
        draft(|p| {
            let templates = &p.file_templates;
            let template = templates.items().get(index)?;
            let file = child
                .and_then(|child| template.children.get(child))
                .unwrap_or(&template.file);
            expand_file_template_includes(&file.text, templates.includes()).err()
        })
    });
    let include_issue = computed(move || {
        let index = include_index.get();
        draft(|p| {
            let templates = &p.file_templates;
            let include = templates.includes().get(index)?;
            expand_file_template_includes(&include.text, templates.includes()).err()
        })
    });
    let scheme_issues = computed(|| draft(|p| p.file_templates.include_diagnostics()));
    let empty = || draft(|p| p.file_templates.items().is_empty());
    let duplicate_disabled = move || {
        empty()
            || (current.1.get().is_some() && current.get().children.len() >= MAX_TEMPLATE_CHILDREN)
    };
    let include_empty = || draft(|p| p.file_templates.includes().is_empty());

    let scheme_open = signal(false);
    let scheme_name = signal(String::new());
    let scheme_attempted = signal(false);

    let include_actions = view()
        .flex_row()
        .items_center()
        .gap_1()
        .child(
            icon_button(
                Lucide::Plus,
                tr("customization.create_include"),
                || false,
                move || {
                    let base = nsh_core::t!("customization.include");
                    let mut candidate = base.clone();
                    let mut suffix = 2usize;
                    while draft(|p| {
                        p.file_templates
                            .includes()
                            .iter()
                            .any(|include| include.name.eq_ignore_ascii_case(&candidate))
                    }) {
                        candidate = format!("{base} {suffix}");
                        suffix += 1;
                    }
                    edit(|p| {
                        p.file_templates.includes_mut().push(FileTemplateInclude {
                            name: candidate.clone(),
                            text: String::new(),
                        });
                    });
                    let index = draft(|p| p.file_templates.includes().len().saturating_sub(1));
                    include_index.set(index);
                },
            )
            .test_id("include-add"),
        )
        .child(
            icon_button(
                Lucide::Trash,
                tr("customization.remove"),
                || false,
                move || {
                    let index = include_index.get_untracked();
                    edit(|p| {
                        let includes = p.file_templates.includes_mut();
                        if index < includes.len() {
                            includes.remove(index);
                        }
                    });
                    let len = draft(|p| p.file_templates.includes().len());
                    include_index.set(index.min(len.saturating_sub(1)));
                },
            )
            .test_id("include-remove")
            .disabled(include_empty),
        );

    column()
        .child(
            row()
                .child(text(tr("customization.scheme")).text_size(px(13.)))
                .child(dynamic(move || {
                    let (active, names) = schemes.get();
                    let mut menu = crate::theme::combo("customization.scheme", move || {
                        let active = schemes.get().0;
                        if active.is_empty() {
                            tr("customization.default_scheme")()
                        } else {
                            SharedString::from(active)
                        }
                    });
                    let default_selected = active.is_empty();
                    menu = menu.child(
                        icon_menu_radio_action(
                            move || default_selected,
                            tr("customization.default_scheme"),
                            move || {
                                edit(|p| p.file_templates.select_scheme(""));
                                pages.file.set(0);
                                pages.child.set(None);
                                include_index.set(0);
                            },
                        )
                        .test_id("scheme-default"),
                    );
                    for name in names {
                        let selected = active == name;
                        let select_name = name.clone();
                        let label = SharedString::from(name.clone());
                        menu = menu.child(
                            icon_menu_radio_action(
                                move || selected,
                                label,
                                move || {
                                    edit(|p| p.file_templates.select_scheme(&select_name));
                                    pages.file.set(0);
                                    pages.child.set(None);
                                    include_index.set(0);
                                },
                            )
                            .test_id(&format!("scheme-{name}")),
                        );
                    }
                    menu
                }))
                .child(
                    icon_button(
                        Lucide::Plus,
                        tr("customization.new_scheme"),
                        || false,
                        move || {
                            scheme_name.set(String::new());
                            scheme_attempted.set(false);
                            scheme_open.set(true);
                        },
                    )
                    .test_id("template-scheme-add"),
                )
                .child(
                    icon_button(
                        Lucide::Trash,
                        tr("customization.delete_scheme"),
                        || false,
                        move || {
                            edit(|p| {
                                p.file_templates.delete_active_scheme();
                            });
                            pages.file.set(0);
                            pages.child.set(None);
                            include_index.set(0);
                        },
                    )
                    .test_id("template-scheme-remove")
                    .disabled(move || draft(|p| p.file_templates.active_scheme().is_none())),
                ),
        )
        .child(
            row()
                .child(
                    view().w(px(142.)).child(toolbar(
                        icon_button(
                            Lucide::Plus,
                            tr("customization.create"),
                            || false,
                            move || current.insert(),
                        )
                        .test_id("template-add"),
                        move || current.duplicate(),
                        duplicate_disabled,
                        move || current.remove(),
                        move || current.restore(),
                        RestoreSpec {
                            label: "customization.restore",
                            disabled: || false,
                            hint: None,
                        },
                        empty,
                    )),
                )
                .child(
                    secondary_icon_button(
                        Lucide::FilePlus,
                        tr("customization.create_child"),
                        move || current.child(),
                    )
                    .disabled(move || {
                        empty() || current.get().children.len() >= MAX_TEMPLATE_CHILDREN
                    })
                    .test_id("template-child"),
                ),
        )
        .child(table(current.list(), 132.))
        .child(when(
            move || !empty(),
            move || {
                column()
                    .child(when(
                        move || current.1.get().is_none(),
                        move || {
                            field(
                                "customization.name",
                                move || current.get().name,
                                move |v| current.update(|t| t.name = v),
                            )
                        },
                    ))
                    .child(field(
                        "customization.extension",
                        move || current.file().extension,
                        move |v| current.update_file(|f| f.extension = v),
                    ))
                    .child(area(
                        "customization.template_text",
                        move || current.file().text,
                        move |v| current.update_file(|f| f.text = v),
                    ))
                    .child(when(
                        move || template_issue.get().is_some(),
                        move || {
                            text(move || {
                                template_issue
                                    .get()
                                    .map(|error| crate::i18n::include_error_message(&error))
                                    .unwrap_or_default()
                            })
                            .test_id("template-include-error")
                            .w_full()
                            .text_size(px(12.))
                            .text_color(|| theme().destructive)
                        },
                    ))
                    .child(
                        row()
                            .child(option_checkbox(
                                "customization.reformat",
                                move || current.get().reformat,
                                move |v| current.update(|t| t.reformat = v),
                            ))
                            .child(option_checkbox(
                                "customization.live",
                                move || current.get().live,
                                move |v| current.update(|t| t.live = v),
                            )),
                    )
            },
        ))
        .child(area(
            "customization.header",
            || draft(|p| p.file_templates.header().to_owned()),
            |v| edit(|p| *p.file_templates.header_mut() = v),
        ))
        .child(
            column()
                .child(section_header(
                    tr("customization.includes"),
                    Some(include_actions.into_element()),
                ))
                .child(hint("customization.include_hint"))
                .child(table(
                    dynamic(move || {
                        let mut rows = view().w_full().flex_col();
                        for (i, name) in include_names.get().into_iter().enumerate() {
                            let label = name.clone();
                            rows = rows.child(item(
                                format!("include-item-{i}"),
                                move || {
                                    if label.is_empty() {
                                        nsh_core::t!("customization.untitled")
                                    } else {
                                        label.clone()
                                    }
                                },
                                move || include_index.get() == i,
                                move || include_index.set(i),
                            ));
                        }
                        rows
                    }),
                    112.,
                ))
                .child(when(
                    move || !include_empty(),
                    move || {
                        column()
                            .child(field(
                                "customization.include_name",
                                move || {
                                    let index = include_index.get();
                                    draft(|p| {
                                        p.file_templates
                                            .includes()
                                            .get(index)
                                            .map(|include| include.name.clone())
                                            .unwrap_or_default()
                                    })
                                },
                                move |value| {
                                    edit(|p| {
                                        if let Some(include) = p
                                            .file_templates
                                            .includes_mut()
                                            .get_mut(include_index.get_untracked())
                                        {
                                            include.name = value;
                                        }
                                    });
                                },
                            ))
                            .child(area(
                                "customization.include_text",
                                move || {
                                    let index = include_index.get();
                                    draft(|p| {
                                        p.file_templates
                                            .includes()
                                            .get(index)
                                            .map(|include| include.text.clone())
                                            .unwrap_or_default()
                                    })
                                },
                                move |value| {
                                    edit(|p| {
                                        if let Some(include) = p
                                            .file_templates
                                            .includes_mut()
                                            .get_mut(include_index.get_untracked())
                                        {
                                            include.text = value;
                                        }
                                    });
                                },
                            ))
                            .child(when(
                                move || include_issue.get().is_some(),
                                move || {
                                    text(move || {
                                        include_issue
                                            .get()
                                            .map(|error| crate::i18n::include_error_message(&error))
                                            .unwrap_or_default()
                                    })
                                    .test_id("include-error")
                                    .w_full()
                                    .text_size(px(12.))
                                    .text_color(|| theme().destructive)
                                },
                            ))
                    },
                ))
                .child(when(
                    move || !scheme_issues.get().is_empty(),
                    move || {
                        dynamic(move || {
                            let issues = scheme_issues.get();
                            let mut list = view()
                                .test_id("include-diagnostics")
                                .w_full()
                                .flex_col()
                                .gap_1();
                            for issue in issues {
                                let source = issue.source;
                                let error = issue.error;
                                list = list.child(
                                    text(move || {
                                        let message = crate::i18n::include_error_message(&error);
                                        nsh_core::t!(
                                            "customization.include_diagnostic",
                                            source = source,
                                            message = message
                                        )
                                    })
                                    .w_full()
                                    .text_size(px(12.))
                                    .text_color(|| theme().destructive),
                                );
                            }
                            list
                        })
                    },
                )),
        )
        .child(hint("customization.variables"))
        .child(tool_window(
            "settings-file-template-scheme",
            WindowKind::Dialog,
            (380., 210.),
            tr_string("customization.create_scheme_title"),
            move || scheme_open.get(),
            move |open| scheme_open.set(open),
            move || {
                let close = move || {
                    scheme_attempted.set(false);
                    scheme_open.set(false);
                };
                crate::modals::dismiss_on_escape(close);
                let issue = computed(move || {
                    let value = scheme_name.get();
                    let name = value.trim();
                    if !valid_file_template_scheme_name(name)
                        || draft(|p| p.file_templates.scheme_exists(name))
                    {
                        Some("customization.bad_scheme")
                    } else {
                        None
                    }
                });
                let valid = move || issue.get().is_none();
                let confirm = move || {
                    let name = scheme_name.get_untracked().trim().to_owned();
                    if !valid_file_template_scheme_name(&name)
                        || draft(|p| p.file_templates.scheme_exists(&name))
                    {
                        scheme_attempted.set(true);
                        return;
                    }
                    edit(|p| {
                        p.file_templates.create_scheme(&name);
                    });
                    pages.file.set(0);
                    pages.child.set(None);
                    include_index.set(0);
                    scheme_attempted.set(false);
                    scheme_open.set(false);
                };
                let dialog = nsh_core::element::desktop::current_window();
                let name_ref = element_ref();
                let opened = std::cell::Cell::new(false);
                effect(move || {
                    if let Some(state) = dialog.state()
                        && state.visible
                        && !opened.replace(true)
                    {
                        if !state.focused {
                            dialog.focus();
                        }
                        nsh_core::element::after_render(move || name_ref.focus());
                    }
                });
                let show_issue = move || {
                    (scheme_attempted.get() || !scheme_name.get().trim().is_empty())
                        && issue.get().is_some()
                };
                view()
                    .size_full()
                    .flex_col()
                    .bg(|| theme().background)
                    .child(window_title_bar(
                        Lucide::FolderPlus,
                        tr("customization.create_scheme_title"),
                        None,
                    ))
                    .child(
                        view()
                            .w_full()
                            .flex_1()
                            .min_h(px(0.))
                            .p_3()
                            .flex_col()
                            .gap_2()
                            .child(
                                text(tr("customization.scheme_hint"))
                                    .text_size(px(13.))
                                    .text_color(|| theme().foreground),
                            )
                            .child(
                                text_field()
                                    .test_id("customization.scheme_name")
                                    .element_ref(&name_ref)
                                    .w_full()
                                    .auto_focus(true)
                                    .label(tr("customization.scheme_name"))
                                    .value(move || scheme_name.get())
                                    .on_change(move |value: &str| scheme_name.set(value.to_owned()))
                                    .on_submit(move |_: &str| confirm()),
                            )
                            .child(when(show_issue, move || {
                                text(tr(issue.get().unwrap_or("customization.bad_scheme")))
                                    .test_id("scheme-dialog-error")
                                    .text_size(px(12.))
                                    .text_color(|| theme().destructive)
                            }))
                            .child(
                                view()
                                    .w_full()
                                    .flex_row()
                                    .justify_end()
                                    .gap_2()
                                    .child(
                                        secondary_button(tr("modals.cancel"), close)
                                            .test_id("scheme-dialog-cancel")
                                            .min_w(px(72.)),
                                    )
                                    .child(
                                        primary_button(tr("modals.ok"), confirm)
                                            .test_id("scheme-dialog-ok")
                                            .disabled(move || !valid())
                                            .min_w(px(72.)),
                                    ),
                            ),
                    )
            },
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_extension_copies_stay_unique_valid_and_bounded() {
        assert_eq!(available_child_extension("ts", ["ets", "ts"]), "ts-2");
        assert_eq!(
            available_child_extension("test.ets", ["ets", "test.ets", "test.ets-2"]),
            "test.ets-3"
        );
        assert_eq!(available_child_extension("TS", ["ets", "ts"]), "TS-2");
        assert_eq!(
            available_child_extension("test.ets-4", ["test.ets-4"]),
            "test.ets-2"
        );
        assert_eq!(available_child_extension("foo-1", ["foo-1"]), "foo-1-2");
        assert_eq!(available_child_extension("bad/name", ["ets"]), "bad-name-2");
        assert_eq!(available_child_extension("...", ["ets"]), "ext-2");
        let long = "a".repeat(64);
        let copy = available_child_extension(&long, [long.as_str()]);
        assert!(store::valid_extension(&copy), "{copy}");
        assert_eq!(copy.len(), 64);
        assert!(copy.ends_with("-2"));
    }
}
