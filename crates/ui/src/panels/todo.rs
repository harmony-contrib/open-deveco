//! TODO tool window: configurable markers, filtering and navigation.
use crate::{
    controls::{
        button, icon_button, icon_menu, icon_menu_check_action, menu_action, option_checkbox,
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

fn filters() -> impl IntoElement {
    let rules = computed(|| index().with(|s| s.rules.clone()));
    let patterns = computed(|| index().with(|s| s.patterns.clone().unwrap_or_default()));
    dynamic(move || {
        let mut menu = icon_menu(Lucide::ListFilter, "todo.filter_items", 26.)
            .child(icon_menu_check_action(
                || index().with(|s| s.selected.is_none() && s.selected_filter.is_none()),
                tr("todo.show_all"),
                || todo::choose(None),
            ))
            .child(menu_action(tr("todo.edit_filters"), || {
                if index().with_untracked(|s| s.rules.is_some()) {
                    store::select_settings_page(store::SettingsPage::Todo);
                } else {
                    draft().update(|s| s.expanded = true);
                }
            }));
        if let Some(rules) = rules.get() {
            for filter in rules.filters {
                let selected = filter.clone();
                menu = menu.child(icon_menu_check_action(
                    move || index().with(|s| s.selected_filter.as_ref() == Some(&selected)),
                    SharedString::from(filter.name.clone()),
                    move || todo::choose_filter(filter.clone()),
                ));
            }
        }
        for pattern in patterns.get() {
            let selected = pattern.clone();
            menu = menu.child(icon_menu_check_action(
                move || index().with(|s| s.selected.as_ref() == Some(&selected)),
                SharedString::from(pattern_label(&pattern)),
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
            secondary_button(tr("todo.add"), todo::add_pattern)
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

pub(crate) fn todo_panel() -> impl IntoElement {
    let root = computed(store::current_project_root);
    let rules = computed(|| store::editor_pref(|p| p.customization.todo.clone()));
    effect(move || {
        let current = root.get();
        let rules = rules.get();
        if index().with_untracked(|s| s.root.as_ref() != Some(&current) || s.rules != rules) {
            untracked(todo::refresh_all);
        }
    });
    let expanded = || draft().with(|s| s.expanded);
    let query = computed(|| draft().with(|s| s.filter.trim().to_lowercase()));

    view()
        .test_id("todo-panel")
        .w_full()
        .h_full()
        .min_h(px(0.))
        .flex_col()
        .child(
            super::panel_toolbar()
                .child(super::panel_title(store::BottomTab::Todo))
                .child(
                    text_field()
                        .flex_1()
                        .min_w(px(96.))
                        .max_w(px(300.))
                        .test_id("todo.filter")
                        .placeholder(tr_string("todo.filter"))
                        .value(|| draft().with(|s| s.filter.clone()))
                        .on_change(|v: &str| draft().update(|s| s.filter = v.to_owned())),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(view().test_id("todo.patterns").child(filters()))
                        .child(
                            icon_button(
                                Lucide::RefreshCw,
                                tr("explorer.refresh"),
                                || false,
                                todo::refresh_all,
                            )
                            .test_id("todo.refresh")
                            .tooltip(crate::controls::hint_tooltip(tr("explorer.refresh"))),
                        )
                        .child(super::hide_tool()),
                ),
        )
        .child(
            scroll()
                .test_id("todo.list")
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(
                    view()
                        .w_full()
                        .flex_col()
                        .flex_shrink_0()
                        .child(when(expanded, pattern_editor))
                        .child(when(
                            || draft().with(|s| s.error.is_some()),
                            || {
                                view()
                                    .test_id("todo.pattern-error")
                                    .child(super::error_banner(|| {
                                        draft().with(|s| s.error.clone().unwrap_or_default().into())
                                    }))
                            },
                        ))
                        .child(when(
                            || index().with(|s| s.error.is_some()),
                            || {
                                super::error_banner(|| {
                                    format!(
                                        "{}: {}",
                                        nsh_core::t!("todo.scan_failed"),
                                        index().with(|s| s.error.clone().unwrap_or_default())
                                    )
                                    .into()
                                })
                            },
                        ))
                        .child(when(expanded, || dynamic(patterns)))
                        .child(dynamic(move || results(query.get()))),
                ),
        )
}

fn results(filter: String) -> View {
    let (items, busy, root) = index().with(|s| {
        (
            s.items.clone(),
            s.busy(),
            s.root.clone().unwrap_or_default(),
        )
    });
    let rules = index().with(|s| s.rules.clone());
    let mut grouped: BTreeMap<PathBuf, Vec<&TodoMatch>> = BTreeMap::new();
    for item in items.iter() {
        if !filter.is_empty()
            && !item.text.to_lowercase().contains(&filter)
            && !item.name.to_lowercase().contains(&filter)
            && !item.path.to_string_lossy().to_lowercase().contains(&filter)
        {
            continue;
        }
        grouped.entry(item.path.clone()).or_default().push(item);
    }
    if grouped.is_empty() && (busy || !filter.is_empty()) {
        return view().w_full().p_3().child(
            text(if busy {
                tr("panels.profiler_busy")()
            } else {
                tr("todo.empty")()
            })
            .text_size(px(12.5))
            .text_color(|| theme().muted_foreground),
        );
    }
    let total = grouped.values().map(Vec::len).sum::<usize>();
    let summary = nsh_core::t!("todo.found")
        .replace("{items}", &total.to_string())
        .replace("{files}", &grouped.len().to_string());
    let mut list = view().w_full().flex_col().p_2().gap_1().child(
        text(summary)
            .test_id("todo.summary")
            .px_2()
            .py_1()
            .rounded(px(4.))
            .bg(|| theme().sidebar_accent)
            .text_size(px(12.))
            .text_color(|| theme().sidebar_foreground),
    );
    for (path, entries) in grouped {
        let rel = open_deveco_core::path::to_posix_rel_path(&root, &path)
            .unwrap_or_else(|| path.display().to_string());
        list = list.child(
            text(format!("{rel} ({})", entries.len()))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        );
        for m in entries {
            let rule = rules
                .as_ref()
                .and_then(|r| r.rules.iter().find(|v| v.pattern == m.name));
            let mut label = text(if rule.is_some() {
                m.text.clone()
            } else {
                format!("[{}] {}", m.name, m.text)
            })
            .flex_1()
            .min_w(px(0.))
            .text_size(px(12.))
            .text_color(|| theme().foreground);
            if let Some(rule) = rule {
                if rule.italic {
                    label = label.italic();
                }
                if rule.bold {
                    label = label.font_weight(FontWeight::BOLD);
                }
                if let Ok(color) = Hsla::parse_hex(&rule.foreground) {
                    label = label.text_color(color);
                }
                if let Ok(color) = Hsla::parse_hex(&rule.background) {
                    label = label.bg(color);
                }
                if let Ok(tint) = Hsla::parse_hex(&rule.effect_color) {
                    label = crate::highlighter::apply_todo_effect(label, rule.effect, tint);
                }
            }
            let jump_path = m.path.clone();
            let line = m.line;
            let col = m.column;
            list = list.child(
                button()
                    .test_id("todo.match")
                    .w_full()
                    .pl_4()
                    .py_1()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .hover(|s| s.bg(|| theme().accent))
                    .on_press(move || store::open_diagnostic_location(jump_path.clone(), line, col))
                    .child(
                        text(format!("{}:{}", m.line, m.column))
                            .w(px(54.))
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(rule.map(|rule| {
                        text(match rule.icon {
                            TodoIcon::Check => "✓",
                            TodoIcon::Question => "?",
                            TodoIcon::Important => "!",
                        })
                        .text_size(px(13.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(|| theme().primary)
                    }))
                    .child(label),
            );
        }
    }
    list
}
