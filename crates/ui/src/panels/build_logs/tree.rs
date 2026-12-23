use super::*;
use crate::{
    controls::{FloatingMenuItem, rows::Rows, semantic_icon, show_floating_context_menu},
    i18n::diagnostic_message,
    icons::{Tone, diagnostic_icon},
};
use open_deveco_core::{Diagnostic, DiagnosticSeverity};

pub(super) fn visible(m: Model, i: usize) -> bool {
    m.summary.with(|s| {
        s.diagnostics
            .get(i)
            .is_some_and(|d| d.severity != DiagnosticSeverity::Warning || m.warnings.get())
    })
}

pub(super) fn has_issues(m: Model) -> bool {
    (0..m.summary.get().diagnostics.len()).any(|i| visible(m, i))
}

fn open(d: &Diagnostic) {
    if !d.file.as_os_str().is_empty() {
        store::open_diagnostic_location(d.file.clone(), d.line, d.column);
    }
}

pub(super) fn navigate(m: Model, forward: bool) {
    let summary = m.summary.get();
    let n = summary.diagnostics.len();
    let start = match m.selection.get() {
        Selection::Issue(i) => i,
        _ if forward => n.saturating_sub(1),
        _ => 0,
    };
    let Some(index) = (1..=n)
        .map(|step| {
            if forward {
                (start + step) % n
            } else {
                (start + n - step) % n
            }
        })
        .find(|&i| visible(m, i))
    else {
        return;
    };
    m.tree.set(true);
    m.expanded.set(true);
    m.folded.update(|paths| {
        paths.remove(&summary.diagnostics[index].file);
    });
    m.selection.set(Selection::Issue(index));
    open(&summary.diagnostics[index]);
}

fn root_label(page: Page, summary: &Summary) -> String {
    let sync = page == Page::Sync;
    let key = match summary.status {
        Status::Idle => "analysis.output",
        Status::Running => return store::progress_label().to_string(),
        Status::Success if sync => "status.sync_completed",
        Status::Success => "status.build_finished",
        Status::Failed if sync => "status.sync_failed",
        Status::Failed => "status.build_failed",
        Status::Cancelled => "status.task_stopped",
    };
    let mut label = tr(key)().to_string();
    let name = store::project_name();
    if !name.is_empty() {
        label = format!("{name}: {label}");
    }
    label
}

fn status_icon(status: Status) -> AnyElement {
    let (icon, tone) = match status {
        Status::Success => (Lucide::CircleCheck, Tone::Success),
        Status::Failed => (Lucide::CircleX, Tone::Error),
        Status::Cancelled => (Lucide::Ban, Tone::Neutral),
        Status::Idle => (Lucide::Hammer, Tone::Neutral),
        Status::Running => return spinner_icon(15., || color(theme().ring)).into_element(),
    };
    lucide_icon(icon, 15., move || color(tone.color())).into_element()
}

fn label(value: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(value)
        .flex_1()
        .min_w(px(0.))
        .text_size(px(12.5))
        .truncate()
        .text_color(|| theme().foreground)
}

fn time(ms: u64) -> impl IntoElement {
    text(if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{} s {} ms", ms / 1000, ms % 1000)
    })
    .text_size(px(11.5))
    .text_color(|| theme().muted_foreground)
    .flex_shrink_0()
}

fn row(m: Model, item: nsh_base::ButtonElement, key: Selection) -> nsh_base::ButtonElement {
    let selected = move || m.selection.get() == key;
    item.w_full()
        .min_w(px(0.))
        .h(px(24.))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap_1p5()
        .pr_2()
        .pl(px(if key == Selection::Root { 3. } else { 27. }))
        .rounded(px(4.))
        .selected(selected)
        .bg(move || {
            if selected() {
                theme().ring.opacity(0.16)
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| {
            s.bg(move || {
                if selected() {
                    theme().ring.opacity(0.19)
                } else {
                    theme().accent
                }
            })
        })
}

pub(super) fn location(d: &Diagnostic) -> Option<String> {
    if d.file.as_os_str().is_empty() {
        return None;
    }
    let mut label = d.file.display().to_string();
    if d.line > 0 {
        label.push_str(&format!(":{}", d.line));
        if d.column > 0 {
            label.push_str(&format!(":{}", d.column));
        }
    }
    Some(label)
}

fn list(m: Model, summary: Arc<Summary>, rows: Rows) -> View {
    let expanded = m.expanded.get();
    let issues: Vec<_> = summary
        .diagnostics
        .iter()
        .enumerate()
        .filter(|(i, _)| visible(m, *i))
        .collect();
    let has_children = !issues.is_empty() || !summary.tasks.is_empty();
    let toggle_root = move || {
        rows.restore_after_render(0);
        m.expanded.update(|v| *v = !*v);
    };
    let root = rows
        .node(
            || 0,
            0,
            element_ref(),
            move || has_children.then_some(expanded),
            toggle_root,
        )
        .on_press(move || {
            if m.selection.get_untracked() == Selection::Root && has_children {
                toggle_root()
            }
            m.selection.set(Selection::Root);
        });
    let mut root = row(m, root, Selection::Root)
        .test_id("build-root")
        .child(if has_children {
            lucide_icon(
                if expanded {
                    Lucide::ChevronDown
                } else {
                    Lucide::ChevronRight
                },
                14.,
                || color(theme().muted_foreground),
            )
            .into_element()
        } else {
            view().w(px(14.)).into_element()
        })
        .child(status_icon(summary.status))
        .child(label(move || root_label(m.page, &m.summary.get())));
    for severity in [DiagnosticSeverity::Error, DiagnosticSeverity::Warning] {
        let count = issues
            .iter()
            .filter(|(_, d)| d.severity == severity)
            .count();
        if count > 0 {
            let (icon, key) = diagnostic_icon(severity);
            root = root.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_0p5()
                    .tooltip(crate::controls::hint_tooltip(tr(key)))
                    .child(semantic_icon(icon, 12.))
                    .child(
                        text(count.to_string())
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    ),
            );
        }
    }
    if let Some(ms) = summary.elapsed_ms {
        root = root.child(time(ms));
    }
    let mut list = view().flex_col().w_full().min_w(px(0.)).p_1().child(root);
    if !expanded {
        return list;
    }
    // Keep the log's first occurrence order, including interleaved files.
    let mut slots = std::collections::HashMap::new();
    let mut groups: Vec<Vec<(usize, &Diagnostic)>> = Vec::new();
    for (index, diagnostic) in issues {
        let slot = *slots.entry(&diagnostic.file).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[slot].push((index, diagnostic));
    }
    let mut rank = 0;
    for group in groups {
        let (first, diagnostic) = group[0];
        let path = diagnostic.file.clone();
        if !path.as_os_str().is_empty() {
            rank += 1;
            let key = Selection::File(first);
            let open = !m.folded.with(|paths| paths.contains(&path));
            let dir = path.clone();
            let toggle = move || {
                rows.restore_after_render(rank);
                m.folded.update(|paths| {
                    if !paths.remove(&dir) {
                        paths.insert(dir.clone());
                    }
                })
            };
            let item = rows
                .node(
                    move || rank,
                    1,
                    element_ref(),
                    move || Some(open),
                    toggle.clone(),
                )
                .on_press(move || {
                    if m.selection.get_untracked() == key {
                        toggle();
                    }
                    m.selection.set(key);
                });
            let title = path
                .strip_prefix(store::current_project_root())
                .unwrap_or(&path)
                .display()
                .to_string();
            list = list.child(
                row(m, item, key)
                    .test_id(&format!("build-file-{first}"))
                    .child(lucide_icon(
                        if open {
                            Lucide::ChevronDown
                        } else {
                            Lucide::ChevronRight
                        },
                        14.,
                        || color(theme().muted_foreground),
                    ))
                    .child(label(title))
                    .child(
                        text(group.len().to_string())
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    ),
            );
            if !open {
                continue;
            }
        }
        for (i, d) in group {
            rank += 1;
            let key = Selection::Issue(i);
            let anchor = element_ref();
            effect(move || {
                if m.selection.get() == key {
                    nsh_core::element::after_render(move || anchor.reveal(Default::default()));
                }
            });
            let message = diagnostic_message(d);
            let file = d.file.file_name().unwrap_or_default().to_string_lossy();
            let hint = location(d).map_or_else(
                || message.clone(),
                |location| format!("{location}\n{message}"),
            );
            let issue = d.clone();
            let item = rows
                .node(move || rank, 2, anchor, || None, || {})
                .on_press(move || {
                    if m.selection.get_untracked() == key {
                        open(&issue);
                    }
                    m.selection.set(key);
                });
            let menu_diag = d.clone();
            let menu_message = message.clone();
            list = list.child(
                row(m, item, key)
                    .pl(px(43.))
                    .test_id(&format!("build-issue-{i}"))
                    .tooltip(crate::controls::hint_tooltip(SharedString::from(hint)))
                    .child(semantic_icon(diagnostic_icon(d.severity).0, 14.))
                    .child(label(message))
                    .child((!file.is_empty()).then(|| {
                        text(if d.line > 0 {
                            format!("{file}:{}", d.line)
                        } else {
                            file.into_owned()
                        })
                        .text_size(px(11.5))
                        .max_w(px(112.))
                        .truncate()
                        .text_color(|| theme().muted_foreground)
                    }))
                    .on_context_menu(move |event: &ContextMenuEvent| {
                        let open_diag = menu_diag.clone();
                        let fix_diag = menu_diag.clone();
                        let copy_location = location(&menu_diag).map(|location| {
                            format!("{location}  {}", diagnostic_message(&menu_diag))
                        });
                        let code = menu_diag.code.clone().or_else(|| {
                            crate::store::hilog::extract_error_code(&menu_diag.message)
                        });
                        let mut menu = vec![
                            FloatingMenuItem::action(
                                Some(Lucide::FileCode),
                                nsh_core::t!("context.open"),
                                None,
                                false,
                                move || open(&open_diag),
                            ),
                            FloatingMenuItem::action(
                                Some(Lucide::Sparkles),
                                nsh_core::t!("ai.fix_action"),
                                None,
                                fix_diag.file.as_os_str().is_empty(),
                                move || store::ai::fix(fix_diag.clone()),
                            ),
                        ];
                        if let Some(code) = code {
                            menu.push(FloatingMenuItem::action(
                                Some(Lucide::BookOpen),
                                nsh_core::t!("hilog.search_error"),
                                None,
                                false,
                                move || store::source::reference::open_query(code.clone()),
                            ));
                        }
                        menu.push(FloatingMenuItem::divider());
                        let message = menu_message.clone();
                        menu.push(FloatingMenuItem::action(
                            Some(Lucide::Copy),
                            nsh_core::t!("context.copy_message"),
                            None,
                            false,
                            move || crate::panels::console::copy(message.clone()),
                        ));
                        if let Some(location) = copy_location {
                            menu.push(FloatingMenuItem::action(
                                Some(Lucide::Copy),
                                nsh_core::t!("context.copy_message_location"),
                                None,
                                false,
                                move || crate::panels::console::copy(location.clone()),
                            ));
                        }
                        show_floating_context_menu(event.page_position, menu)
                    }),
            );
        }
    }
    let offset = rank + 1;
    for (i, task) in summary.tasks.iter().enumerate() {
        let key = Selection::Task(i);
        let item = rows
            .leaf(move || offset + i, 1)
            .on_press(move || m.selection.set(key));
        let mut line = row(m, item, key)
            .test_id(&format!("build-task-{i}"))
            .h(px(if m.page == Page::Sync { 40. } else { 24. }))
            .child(if m.page == Page::Sync {
                status_icon(
                    if summary.status == Status::Success || i + 1 < summary.tasks.len() {
                        Status::Success
                    } else {
                        summary.status
                    },
                )
            } else {
                lucide_icon(Lucide::Hammer, 13., || color(theme().muted_foreground)).into_element()
            })
            .child(label(phase(m.page, task)));
        if task.cached {
            line = line.child(
                text(tr("analysis.cached"))
                    .text_size(px(11.))
                    .text_color(|| theme().muted_foreground),
            );
        }
        list = list.child(line.child(time(task.elapsed_ms)));
    }
    list
}

pub(super) fn panel(m: Model) -> impl IntoElement {
    let rows = Rows::new();
    scroll()
        .test_id("build-tree")
        .w_full()
        .h_full()
        .child(dynamic(move || {
            list(m, m.summary.get(), rows).into_element()
        }))
}
