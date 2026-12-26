//! TODO tool window: configurable markers, filtering and navigation.
mod model;
mod preview;
mod toolbar;
mod tree;

use crate::{
    controls::{
        button, icon_button, icon_menu, icon_menu_radio_action, menu_action, option_checkbox,
        secondary_button, text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    store::{
        self,
        todo::{self, draft, index},
    },
};
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::{TodoMatch, TodoPattern, model::TodoIcon};
use std::{collections::BTreeMap, path::PathBuf};

fn pattern_label(pattern: &TodoPattern) -> String {
    if pattern.regex {
        format!(
            "{}  ·  {}",
            pattern.pattern,
            nsh_core::t!("device_tools.regex")
        )
    } else {
        pattern.pattern.clone()
    }
}

fn edit_filters() {
    todo::close_editor();
    store::select_settings_page(store::SettingsPage::Todo);
}

fn open_project_rules() {
    if index().with_untracked(|s| s.rules.is_none() && s.patterns.is_some()) {
        draft().update(|s| s.expanded = true);
    }
}

fn filters() -> impl IntoElement {
    let rules = computed(|| index().with(|s| s.rules.clone()));
    let patterns = computed(|| index().with(|s| s.patterns.clone().unwrap_or_default()));
    dynamic(move || {
        let mut menu = icon_menu(Lucide::ListFilter, "todo.filter_items", 26.)
            .child(icon_menu_radio_action(
                || index().with(|s| s.selected.is_none() && s.selected_filter.is_none()),
                tr("todo.show_all"),
                || todo::choose(None),
            ))
            .child(menu_action(tr("todo.edit_filters"), edit_filters));
        if let Some(rules) = rules.get() {
            for filter in rules.filters {
                let selected = filter.clone();
                menu = menu.child(icon_menu_radio_action(
                    move || index().with(|s| s.selected_filter.as_ref() == Some(&selected)),
                    SharedString::from(filter.name.clone()),
                    move || todo::choose_filter(filter.clone()),
                ));
            }
        } else {
            menu = menu.child(menu_action(
                tr("todo_tools.project_rules"),
                open_project_rules,
            ));
        }
        for pattern in patterns.get() {
            let selected = pattern.clone();
            menu = menu.child(icon_menu_radio_action(
                move || index().with(|s| s.selected.as_ref() == Some(&selected)),
                SharedString::from(if rules.get().is_some() {
                    pattern.name.clone()
                } else {
                    pattern_label(&pattern)
                }),
                move || todo::choose(Some(pattern.clone())),
            ));
        }
        menu
    })
}

fn pattern_editor() -> View {
    view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .px_2()
        .py_1()
        .gap_2()
        .child(
            super::escape_field(todo::close_editor)
                .flex_1()
                .min_w(px(125.))
                .test_id("todo.new-pattern")
                .auto_focus(true)
                .placeholder(tr_string("todo.pattern"))
                .value(|| draft().with(|s| s.pattern.clone()))
                .on_change(|v: &str| {
                    draft().update(|s| {
                        s.pattern = v.to_owned();
                        s.error = None;
                    })
                })
                .on_submit(|_: &str| todo::add_pattern()),
        )
        .child(option_checkbox(
            "device_tools.regex",
            || draft().with(|s| s.regex),
            |v| {
                draft().update(|s| {
                    s.regex = v;
                    s.error = None;
                })
            },
        ))
        .child(
            secondary_button(
                || {
                    if draft().with(|d| d.editing.is_some()) {
                        tr("lookup.save")()
                    } else {
                        tr("todo.add")()
                    }
                },
                todo::add_pattern,
            )
            .test_id("todo.add")
            .disabled(|| {
                draft().with(|s| s.pattern.trim().is_empty())
                    || index().with(|s| s.patterns.is_none())
            }),
        )
        .child(
            icon_button(
                Lucide::X,
                tr("tab_menu.close"),
                || false,
                todo::close_editor,
            )
            .test_id("todo.close-patterns"),
        )
}

fn patterns() -> View {
    let mut list = view()
        .flex_col()
        .w_full()
        .px_2()
        .py_1()
        .accessible(true)
        .label(tr("todo.patterns"));
    for pattern in index().with(|s| s.patterns.clone().unwrap_or_default()) {
        let label = pattern_label(&pattern);
        let edit = pattern.clone();
        list = list.child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(label.clone())
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground)
                        .tooltip(crate::controls::hint_tooltip(SharedString::from(label))),
                )
                .child(
                    icon_button(
                        Lucide::Pencil,
                        tr("menu.edit"),
                        || false,
                        move || todo::edit_pattern(&edit),
                    )
                    .test_id("todo.edit")
                    .tooltip(crate::controls::hint_tooltip(tr("menu.edit"))),
                )
                .child(
                    icon_button(
                        Lucide::Trash,
                        tr("todo.remove"),
                        || false,
                        move || todo::remove_pattern(&pattern),
                    )
                    .test_id("todo.remove")
                    .tooltip(crate::controls::hint_tooltip(tr("todo.remove"))),
                ),
        );
    }
    list
}

fn focus_editor() {
    crate::projects::after_render(|| {
        crate::plugins::EditorTarget::active().focus_source();
    });
}

pub(crate) fn todo_panel() -> impl IntoElement {
    let root = computed(store::current_project_root);
    let rules = computed(|| store::editor_pref(|p| p.customization.todo.clone()));
    effect(move || {
        let current = root.get();
        let rules = rules.get();
        if model::options().with_untracked(|o| o.root.as_ref() != Some(&current)) {
            model::reset(current.clone());
        }
        let expected = (!current.as_os_str().is_empty()).then_some(current);
        if index()
            .with_untracked(|s| s.root != expected || (expected.is_some() && s.rules != rules))
        {
            untracked(todo::refresh_all);
        }
    });
    todo::watch_buffers();
    let panel = element_ref();
    let focused = signal(false);
    panel.on_focus_in(move || focused.set(true));
    panel.on_focus_out(move || focused.set(false));
    effect(move || {
        if focused.get() && !crate::modals::is_open() {
            crate::modals::dismiss_on_escape(|| {
                if draft().with_untracked(|s| s.expanded) {
                    todo::close_editor();
                } else {
                    focus_editor();
                }
            });
        }
    });
    let narrow = signal(false);
    let stacked = signal(false);
    let results = model::results();
    view()
        .test_id("todo-panel")
        .element_ref(&panel)
        .size_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex_col()
        .on_layout(move |b: &Bounds<Points>| {
            narrow.set(b.size.width < px(735.));
            stacked.set(b.size.width < px(455.));
        })
        .child(toolbar::title(narrow))
        .child(
            view()
                .w_full()
                .min_h(px(0.))
                .flex_1()
                .flex_row()
                .child(toolbar::actions(results))
                .child(
                    view()
                        .h_full()
                        .min_w(px(0.))
                        .flex_1()
                        .child(dynamic(move || {
                            let narrow = stacked.get();
                            let preview = move || {
                                !model::options().with(|s| s.hide_preview)
                                    && !draft().with(|s| s.expanded)
                                    && (!narrow || matches!(model::selected(), model::Key::Hit(..)))
                            };
                            let panel = if narrow {
                                nsh_base::v_resizable()
                            } else {
                                nsh_base::h_resizable()
                            };
                            panel
                                .handle_class(
                                    "bg-border group-hover:bg-primary group-active:bg-primary",
                                )
                                .child(
                                    nsh_base::resizable_panel()
                                        .min_size(px(if narrow { 58. } else { 138. }))
                                        .child(tree::panel(results)),
                                )
                                .child(
                                    nsh_base::resizable_panel()
                                        .visible(preview)
                                        .min_size(px(if narrow { 48. } else { 140. }))
                                        .child(when(preview, move || preview::panel(results))),
                                )
                        })),
                ),
        )
}
