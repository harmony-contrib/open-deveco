//! TODO tool window: configurable literal/regex markers grouped by file,
//! supporting filtering, jump-to-location and incremental single-file refresh.
use crate::{
    controls::{icon_button, option_checkbox, secondary_button, text_field},
    i18n::{tr, tr_string},
    icons::Lucide,
    plugins::background_task,
    services::app_services,
    store,
};
use nsh_base::{button, theme};
use nsh_core::prelude::*;
use open_deveco_core::{TodoMatch, TodoPattern};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Default)]
struct TodoState {
    patterns: Vec<TodoPattern>,
    matches: Vec<TodoMatch>,
    filter: String,
    new_pattern: String,
    new_regex: bool,
    busy: bool,
    loaded_root: Option<PathBuf>,
}

fn todo_state() -> Signal<TodoState> {
    crate::projects::local::<TodoState>()
}

pub(crate) fn refresh_all() {
    let root = store::current_project_root();
    if root.as_os_str().is_empty() {
        return;
    }
    let project = app_services().project;
    let saved_patterns = todo_state().with_untracked(|s| {
        if s.patterns.is_empty() {
            project
                .load_todo_patterns(&root)
                .unwrap_or_else(|_| TodoPattern::defaults())
        } else {
            s.patterns.clone()
        }
    });
    todo_state().update(|s| {
        s.busy = true;
        s.patterns = saved_patterns.clone();
        s.loaded_root = Some(root.clone());
    });
    background_task(
        move |_| {
            project
                .scan_todos(&root, &saved_patterns)
                .map_err(|e| e.to_string())
        },
        |res| {
            todo_state().update(|s| {
                s.busy = false;
                if let Ok(items) = res {
                    s.matches = items;
                }
            });
        },
    );
}

#[allow(dead_code)]
pub(crate) fn refresh_file(path: PathBuf) {
    let patterns = todo_state().with_untracked(|s| s.patterns.clone());
    if patterns.is_empty() {
        return;
    }
    let project = app_services().project;
    let target = path.clone();
    background_task(
        move |_| {
            project
                .scan_todos_in_file(&target, &patterns)
                .map_err(|e| e.to_string())
        },
        move |res| {
            if let Ok(updated) = res {
                todo_state().update(|s| {
                    s.matches.retain(|m| m.path != path);
                    s.matches.extend(updated);
                    s.matches
                        .sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
                });
            }
        },
    );
}

fn add_pattern() {
    let (pattern, regex) =
        todo_state().with_untracked(|s| (s.new_pattern.trim().to_owned(), s.new_regex));
    if pattern.is_empty() {
        return;
    }
    let root = store::current_project_root();
    let patterns = todo_state().with_untracked(|s| {
        let mut next = if s.patterns.is_empty() {
            TodoPattern::defaults()
        } else {
            s.patterns.clone()
        };
        if !next
            .iter()
            .any(|p| p.pattern == pattern && p.regex == regex)
        {
            next.push(TodoPattern {
                name: pattern.clone(),
                pattern,
                regex,
            });
        }
        next
    });
    let _ = app_services().project.save_todo_patterns(&root, &patterns);
    todo_state().update(|s| {
        s.patterns = patterns;
        s.new_pattern.clear();
        s.new_regex = false;
    });
    refresh_all();
}

pub(crate) fn todo_panel() -> impl IntoElement {
    let root = computed(store::current_project_root);
    effect(move || {
        let current = root.get();
        untracked(|| {
            if !current.as_os_str().is_empty()
                && todo_state().with_untracked(|s| s.loaded_root.as_ref() != Some(&current))
            {
                refresh_all();
            }
        });
    });

    view()
        .test_id("todo-panel")
        .w_full()
        .h_full()
        .min_h(px(0.))
        .flex_col()
        .child(
            super::tool_header()
                .border_b_1()
                .border_color(|| theme().border)
                .child(super::panel_title(store::BottomTab::Todo))
                .child(
                    text_field()
                        .w(px(180.))
                        .test_id("todo.filter")
                        .placeholder(tr_string("todo.filter"))
                        .value(|| todo_state().with(|s| s.filter.clone()))
                        .on_change(|v: &str| todo_state().update(|s| s.filter = v.to_owned())),
                )
                .child(
                    text_field()
                        .w(px(140.))
                        .test_id("todo.new-pattern")
                        .placeholder(tr_string("todo.pattern"))
                        .value(|| todo_state().with(|s| s.new_pattern.clone()))
                        .on_change(|v: &str| todo_state().update(|s| s.new_pattern = v.to_owned()))
                        .on_submit(|_: &str| add_pattern()),
                )
                .child(option_checkbox(
                    "device_tools.regex",
                    || todo_state().with(|s| s.new_regex),
                    |v| todo_state().update(|s| s.new_regex = v),
                ))
                .child(secondary_button(tr("todo.add"), add_pattern))
                .child(view().flex_1())
                .child(icon_button(
                    Lucide::RefreshCw,
                    tr("explorer.refresh"),
                    || false,
                    refresh_all,
                ))
                .child(super::hide_tool()),
        )
        .child(scroll().flex_1().w_full().min_h(px(0.)).child(dynamic(|| {
            let (items, filter, busy) =
                todo_state().with(|s| (s.matches.clone(), s.filter.trim().to_lowercase(), s.busy));
            let root = store::current_project_root();
            let mut grouped: BTreeMap<PathBuf, Vec<TodoMatch>> = BTreeMap::new();
            for item in items {
                if !filter.is_empty()
                    && !item.text.to_lowercase().contains(&filter)
                    && !item.name.to_lowercase().contains(&filter)
                    && !item.path.to_string_lossy().to_lowercase().contains(&filter)
                {
                    continue;
                }
                grouped.entry(item.path.clone()).or_default().push(item);
            }
            if grouped.is_empty() {
                return view()
                    .w_full()
                    .p_3()
                    .child(
                        text(if busy {
                            tr("panels.profiler_busy")()
                        } else {
                            tr("todo.empty")()
                        })
                        .text_size(px(12.5))
                        .text_color(|| theme().muted_foreground),
                    )
                    .into_element();
            }
            let mut list = view().w_full().flex_col().p_2().gap_1();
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
                    let jump_path = m.path.clone();
                    let line = m.line;
                    let col = m.column;
                    list = list.child(
                        button()
                            .w_full()
                            .pl_4()
                            .py_1()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .hover(|s| s.bg(|| theme().accent))
                            .on_press(move || {
                                store::open_diagnostic_location(jump_path.clone(), line, col)
                            })
                            .child(
                                text(format!("{}:{}", m.line, m.column))
                                    .w(px(54.))
                                    .text_size(px(11.5))
                                    .text_color(|| theme().muted_foreground),
                            )
                            .child(
                                text(format!("[{}] {}", m.name, m.text))
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(|| theme().foreground),
                            ),
                    );
                }
            }
            list.into_element()
        })))
}
