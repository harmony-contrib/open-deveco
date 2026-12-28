use super::*;
use crate::{
    controls::{
        FloatingMenuItem, icon_menu_radio_action, popup_menu, rows::Rows, scope_chip,
        semantic_icon, show_floating_context_menu,
    },
    i18n::diagnostic_message,
    icons::{Tone, diagnostic_icon},
};
use open_deveco_core::{BuildTaskStatus, BuildTaskTiming, Diagnostic, DiagnosticSeverity};

pub(super) fn visible(m: Model, i: usize) -> bool {
    m.summary.with(|s| {
        s.diagnostics.get(i).is_some_and(|d| {
            let warnings_ok = d.severity != DiagnosticSeverity::Warning || m.warnings.get();
            let issues_ok = !issues_only(m)
                || matches!(
                    d.severity,
                    DiagnosticSeverity::Error | DiagnosticSeverity::Warning
                );
            let module_ok = module_matches(m, module_of_path(&d.file).as_deref().unwrap_or(""));
            warnings_ok && issues_ok && module_ok
        })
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
    let file = &summary.diagnostics[index].file;
    if m.folded.with_untracked(|paths| paths.contains(file)) {
        m.folded.update(|paths| {
            paths.remove(file);
        });
    }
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
    let has_children = !issues.is_empty()
        || !summary.tasks.is_empty()
        || summary
            .sync
            .as_ref()
            .is_some_and(|report| !report.phases.is_empty());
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
            let last_click = std::cell::Cell::new(None::<std::time::Instant>);
            let item = rows
                .node(move || rank, 2, anchor, || None, || {})
                .on_press(move || {
                    let now = std::time::Instant::now();
                    let double = m.selection.get_untracked() == key
                        && last_click.get().is_some_and(|t| {
                            now.duration_since(t) <= std::time::Duration::from_millis(500)
                        });
                    last_click.set(Some(now));
                    m.selection.set(key);
                    if double {
                        open(&issue);
                    }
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
    let project_root = store::current_project_root();
    if m.page == Page::Sync
        && let Some(report) = summary.sync.as_ref()
    {
        let mut position = offset;
        for (flat_index, (depth, phase)) in report.flattened().into_iter().enumerate() {
            if !sync_phase_visible(m, phase) {
                continue;
            }
            let key = Selection::SyncPhase(flat_index);
            let slot = position;
            position += 1;
            let item = rows
                .leaf(move || slot, depth + 1)
                .on_press(move || m.selection.set(key));
            let mut line = row(m, item, key)
                .test_id(&format!("build-sync-{flat_index}"))
                .h(px(if depth == 0 { 34. } else { 28. }))
                .pl(px(22. + depth as f32 * 14.))
                .child(sync_phase_icon(phase.status))
                .child(label(SharedString::from(sync_phase_title(phase))));
            if phase.status.is_issue() && !phase.detail.is_empty() {
                let detail = if let Some(failure) = phase.failure {
                    format!("{}\n{}", failure_label(failure), phase.detail)
                } else {
                    phase.detail.clone()
                };
                line = line.tooltip(crate::controls::hint_tooltip(SharedString::from(detail)));
            }
            if phase.location.is_some() {
                line = line.child(
                    view()
                        .flex_shrink_0()
                        .tooltip(crate::controls::hint_tooltip(SharedString::from(
                            phase
                                .location
                                .as_ref()
                                .map(location_label)
                                .unwrap_or_default(),
                        )))
                        .child(lucide_icon(Lucide::FileCode, 12., || {
                            color(theme().muted_foreground)
                        })),
                );
            }
            if phase.elapsed_ms > 0 {
                line = line.child(time(phase.elapsed_ms));
            }
            list = list.child(line);
        }
    }
    if !(m.page == Page::Sync && summary.sync.is_some()) {
        for (i, task) in summary.tasks.iter().enumerate() {
            let key = Selection::Task(i);
            let item = rows
                .leaf(move || offset + i, 1)
                .on_press(move || m.selection.set(key));
            let status = if m.page == Page::Sync {
                Some(legacy_task_status(&summary, i, task, &project_root))
            } else {
                None
            };
            let mut line = row(m, item, key)
                .test_id(&format!("build-task-{i}"))
                .h(px(if m.page == Page::Sync { 40. } else { 24. }))
                .child(if let Some(status) = status {
                    sync_phase_icon(status)
                } else {
                    lucide_icon(Lucide::Hammer, 13., || color(theme().muted_foreground))
                        .into_element()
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
    }
    list
}

fn diagnostic_mentions_task(
    d: &Diagnostic,
    task: &BuildTaskTiming,
    root: &std::path::Path,
) -> bool {
    if !task.module.is_empty() {
        if super::module_of_path_in(root, &d.file).as_deref() == Some(task.module.as_str()) {
            return true;
        }
        if d.message.contains(&format!(":{}", task.module))
            || d.message.contains(&format!("{}:", task.module))
        {
            return true;
        }
    } else if d.file.as_os_str().is_empty() {
        return true;
    }
    if !task.task.is_empty() {
        let bare = task.task.rsplit('@').next().unwrap_or(&task.task);
        if d.message.contains(&task.task) || d.message.contains(bare) {
            return true;
        }
    }
    false
}

fn legacy_task_status(
    summary: &Summary,
    index: usize,
    task: &BuildTaskTiming,
    root: &std::path::Path,
) -> BuildSyncStatus {
    if task.effective_status() == BuildTaskStatus::Failed {
        return BuildSyncStatus::Failed;
    }
    let has_error = summary.diagnostics.iter().any(|d| {
        d.severity == DiagnosticSeverity::Error && diagnostic_mentions_task(d, task, root)
    });
    if has_error {
        return BuildSyncStatus::Failed;
    }
    let has_warning = summary.diagnostics.iter().any(|d| {
        d.severity == DiagnosticSeverity::Warning && diagnostic_mentions_task(d, task, root)
    });
    if has_warning {
        return BuildSyncStatus::Warning;
    }
    let last = index + 1 == summary.tasks.len();
    match summary.status {
        Status::Cancelled if last => BuildSyncStatus::Cancelled,
        Status::Cancelled => BuildSyncStatus::Pending,
        Status::Failed if last => BuildSyncStatus::Failed,
        Status::Failed if !last => BuildSyncStatus::Pending,
        Status::Running => BuildSyncStatus::Pending,
        Status::Idle => BuildSyncStatus::Pending,
        _ => BuildSyncStatus::Success,
    }
}

fn sync_phase_visible(m: Model, phase: &BuildSyncPhase) -> bool {
    if !module_matches(m, &phase.module) {
        return false;
    }
    !issues_only(m) || phase.has_issue()
}

fn sync_modules(summary: &Summary) -> Vec<String> {
    let mut modules = Vec::new();
    if let Some(report) = &summary.sync {
        modules.extend(report.modules());
    }
    for task in &summary.tasks {
        if !task.module.is_empty() {
            modules.push(task.module.clone());
        }
    }
    for diagnostic in &summary.diagnostics {
        if let Some(module) = module_of_path(&diagnostic.file) {
            modules.push(module);
        }
    }
    modules.sort();
    modules.dedup();
    modules
}

fn sync_header(m: Model) -> View {
    let summary = m.summary.get();
    let modules = sync_modules(&summary);
    let selected_label = m.module.with(|selected| {
        selected
            .clone()
            .unwrap_or_else(|| tr_string("build_sync.all_modules")())
    });
    let mut module_menu = popup_menu().trigger(
        view()
            .test_id("build-sync-module")
            .accessible(true)
            .focusable(true)
            .flex_row()
            .items_center()
            .gap_1()
            .px_1p5()
            .h(px(24.))
            .rounded(px(4.))
            .border_1()
            .border_color(|| theme().border)
            .hover(|s| s.bg(|| theme().accent))
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .child(
                text(selected_label)
                    .max_w(px(110.))
                    .truncate()
                    .text_size(px(11.5))
                    .text_color(|| theme().foreground),
            )
            .child(lucide_icon(Lucide::ChevronDown, 12., || {
                color(theme().muted_foreground)
            })),
    );
    module_menu = module_menu.child(icon_menu_radio_action(
        move || m.module.with(|selected| selected.is_none()),
        tr("build_sync.all_modules"),
        move || m.module.set(None),
    ));
    for module in modules {
        let name = module.clone();
        let label = module.clone();
        module_menu = module_menu.child(icon_menu_radio_action(
            move || {
                m.module
                    .with(|selected| selected.as_deref() == Some(name.as_str()))
            },
            SharedString::from(label),
            move || m.module.set(Some(module.clone())),
        ));
    }
    let mut bar = view()
        .test_id("build-sync-toolbar")
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1()
        .px_1()
        .py_1()
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            icon_button(
                Lucide::RotateCw,
                tr("build_view.rerun"),
                || false,
                output::rerun,
            )
            .test_id("build-sync-rerun")
            .disabled(|| !output::can_rerun()),
        )
        .child(
            scope_chip(
                tr("build_sync.issues_only"),
                move || issues_only(m),
                move || m.issues_only.update(|value| *value = !*value),
            )
            .test_id("build-issues-only"),
        )
        .child(module_menu);
    let report = summary.sync.as_ref();
    let selected_location = match m.selection.get() {
        Selection::SyncPhase(index) => report
            .and_then(|report| report.flattened().get(index).map(|(_, phase)| *phase))
            .and_then(|phase| phase.location.clone()),
        _ => report
            .and_then(|report| {
                report
                    .flattened()
                    .into_iter()
                    .find(|(_, phase)| phase.status == BuildSyncStatus::Failed)
            })
            .and_then(|(_, phase)| phase.location.clone()),
    };
    if let Some(location) = selected_location {
        let target = location.clone();
        bar = bar.child(
            button()
                .test_id("build-sync-location")
                .flex_row()
                .items_center()
                .gap_1()
                .h(px(24.))
                .px_1p5()
                .rounded(px(4.))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .on_press(move || open_location(&target))
                .child(lucide_icon(Lucide::FileCode, 12., || color(theme().ring)))
                .child(
                    text(location_label(&location))
                        .max_w(px(150.))
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(|| theme().foreground),
                ),
        );
    }
    if let Some(report) = report {
        for action in report.repairs().into_iter().take(4) {
            bar = bar.child(repair_button(&action, "build-sync-repair"));
        }
    }
    bar
}

pub(super) fn panel(m: Model) -> impl IntoElement {
    let rows = Rows::new();
    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(dynamic(move || {
            if m.page == Page::Sync {
                sync_header(m).into_element()
            } else {
                view().into_element()
            }
        }))
        .child(
            scroll()
                .test_id("build-tree")
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(dynamic(move || {
                    list(m, m.summary.get(), rows).into_element()
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diagnostic(file: &str, severity: DiagnosticSeverity, message: &str) -> Diagnostic {
        Diagnostic {
            file: file.into(),
            line: 1,
            column: 1,
            severity,
            code: None,
            message: message.into(),
            range: None,
        }
    }

    #[test]
    fn legacy_sync_tasks_map_real_errors_warnings_and_cancellation() {
        let tasks = vec![
            BuildTaskTiming {
                module: "entry".into(),
                task: "ohpm-core install".into(),
                elapsed_ms: 10,
                ..Default::default()
            },
            BuildTaskTiming {
                module: "entry".into(),
                task: "init".into(),
                elapsed_ms: 20,
                ..Default::default()
            },
            BuildTaskTiming {
                module: "entry".into(),
                task: "check".into(),
                elapsed_ms: 30,
                state: BuildTaskStatus::Executed,
                ..Default::default()
            },
        ];
        let warning = Summary {
            status: Status::Success,
            tasks: tasks.clone(),
            diagnostics: vec![diagnostic(
                "entry/src/Main.ets",
                DiagnosticSeverity::Warning,
                "deprecated API",
            )],
            ..Default::default()
        };
        assert_eq!(
            legacy_task_status(&warning, 1, &tasks[1], std::path::Path::new("")),
            BuildSyncStatus::Warning
        );
        let error = Summary {
            status: Status::Failed,
            tasks: tasks.clone(),
            diagnostics: vec![diagnostic(
                "entry/src/Main.ets",
                DiagnosticSeverity::Error,
                "compile failed",
            )],
            ..Default::default()
        };
        assert_eq!(
            legacy_task_status(&error, 0, &tasks[0], std::path::Path::new("")),
            BuildSyncStatus::Failed
        );
        let cancelled = Summary {
            status: Status::Cancelled,
            tasks: tasks.clone(),
            diagnostics: vec![],
            ..Default::default()
        };
        assert_eq!(
            legacy_task_status(&cancelled, 2, &tasks[2], std::path::Path::new("")),
            BuildSyncStatus::Cancelled
        );
        assert_eq!(
            legacy_task_status(&cancelled, 0, &tasks[0], std::path::Path::new("")),
            BuildSyncStatus::Pending
        );
    }
}
