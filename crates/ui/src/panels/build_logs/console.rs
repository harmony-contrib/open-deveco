use super::*;
use crate::{controls::FloatingMenuItem, i18n::diagnostic_message, icons::Tone, panels::console};
use open_deveco_core::Diagnostic;

fn line_diagnostic(m: Model, line: &str) -> Option<Diagnostic> {
    let summary = m.summary.get();
    summary.diagnostics.iter().find_map(|diagnostic| {
        let message = diagnostic_message(diagnostic);
        let location = tree::location(diagnostic).unwrap_or_default();
        let file_name = diagnostic
            .file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let matches_location = !location.is_empty()
            && (line.contains(&location)
                || (!file_name.is_empty()
                    && diagnostic.line > 0
                    && line.contains(&format!("{file_name}:{}", diagnostic.line))));
        (line.contains(&message)
            || (!diagnostic.message.is_empty() && line.contains(&diagnostic.message))
            || matches_location)
            .then(|| diagnostic.clone())
    })
}

fn detail(m: Model, lines: Vec<SharedString>) -> Vec<SharedString> {
    let summary = m.summary.get();
    match m.selection.get() {
        Selection::File(i) if m.tree.get() => {
            if let Some(issue) = summary.diagnostics.get(i) {
                return summary
                    .diagnostics
                    .iter()
                    .enumerate()
                    .filter(|(i, d)| d.file == issue.file && tree::visible(m, *i))
                    .map(|(_, d)| {
                        format!(
                            "{}:{}:{}  {}",
                            d.file.display(),
                            d.line,
                            d.column,
                            diagnostic_message(d)
                        )
                        .into()
                    })
                    .collect();
            }
        }
        Selection::Issue(i) if m.tree.get() => {
            if let Some(d) = summary.diagnostics.get(i) {
                let mut details = Vec::new();
                if let Some(location) = tree::location(d) {
                    details.push(location.into());
                }
                details.push(diagnostic_message(d).into());
                return details;
            }
        }
        Selection::Task(i) if m.tree.get() => {
            if let Some(task) = summary.tasks.get(i) {
                let name = super::super::analyzer::task_name(task);
                let mut result =
                    vec![format!("{}   {} ms", phase(m.page, task), task.elapsed_ms).into()];
                result.extend(lines.into_iter().filter(|s| {
                    if m.page == Page::Sync {
                        let package = s.starts_with("[ohpm-core]");
                        match task.task.as_str() {
                            "ohpm-core install" => return package,
                            "init" | "check" => return !package,
                            _ => {}
                        }
                    }
                    s.contains(&name)
                }));
                return result;
            }
        }
        _ => {}
    }
    lines
}

fn tone(line: &str) -> Tone {
    let lower = line.to_ascii_lowercase();
    // Successful libtest summaries also contain the words "0 failed".
    if lower.trim_start().starts_with("test result: ok.") {
        Tone::Success
    } else if lower.contains("error") || lower.contains("failed") {
        Tone::Error
    } else if lower.contains("warn") {
        Tone::Warning
    } else if lower.contains("build success")
        || (lower.contains("finished") && lower.contains("after"))
    {
        Tone::Success
    } else {
        Tone::Neutral
    }
}

fn current_color(tone: Tone) -> AdaptiveColor {
    if tone == Tone::Neutral {
        theme().foreground
    } else {
        tone.color()
    }
}

pub(super) fn panel(m: Model, wrap: Signal<bool>) -> View {
    let mut controls = console::Controls::new().prefix("build");
    controls.wrap = wrap;
    let version = computed(move || output::version(m.page));
    let source = computed(move || {
        version.get();
        untracked(move || output::lines(m.page))
    });
    let shown = computed(move || detail(m, source.get()));
    let clear = move || {
        store::clear_output_logs();
        m.selection.set(Selection::Root);
    };
    let copy = move || controls.copy_visible(shown);
    let menu = move |index: Option<usize>| {
        let mut items = Vec::new();
        if let Some(index) = index
            && let Some(line) = shown.with(|v| v.get(index).cloned())
            && let Some(diagnostic) = line_diagnostic(m, &line)
        {
            let code = diagnostic
                .code
                .clone()
                .or_else(|| crate::store::hilog::extract_error_code(&line));
            let open = diagnostic.clone();
            let fix = diagnostic.clone();
            items.push(FloatingMenuItem::action(
                Some(Lucide::Sparkles),
                nsh_core::t!("ai.fix_action"),
                None,
                diagnostic.file.as_os_str().is_empty(),
                move || store::ai::fix(fix.clone()),
            ));
            if let Some(code) = code {
                items.push(FloatingMenuItem::action(
                    Some(Lucide::BookOpen),
                    nsh_core::t!("hilog.search_error"),
                    None,
                    false,
                    move || crate::store::source::reference::open_query(code.clone()),
                ));
            }
            if !open.file.as_os_str().is_empty() {
                items.push(FloatingMenuItem::action(
                    Some(Lucide::FileCode),
                    nsh_core::t!("context.open"),
                    None,
                    false,
                    move || {
                        store::open_diagnostic_location(open.file.clone(), open.line, open.column)
                    },
                ));
            }
            items.push(FloatingMenuItem::divider());
        }
        items.extend([
            FloatingMenuItem::divider(),
            FloatingMenuItem::action(
                Some(Lucide::Eraser),
                nsh_core::t!("panels.build_clear"),
                None,
                source.with(Vec::is_empty),
                clear,
            ),
            FloatingMenuItem::action(
                None,
                nsh_core::t!("analysis.build"),
                None,
                false,
                analysis::show,
            ),
        ]);
        items
    };
    view()
        .test_id("build-console")
        .flex_row()
        .h_full()
        .w_full()
        .min_w(px(0.))
        .child(console::output_with(
            shown,
            controls,
            move |i| {
                let tone = shown.with(|v| v.get(i).map_or(Tone::Neutral, |line| tone(line)));
                current_color(tone)
            },
            menu,
        ))
        .child(
            scroll()
                .w(px(35.))
                .flex_shrink_0()
                .h_full()
                .border_l_1()
                .border_color(|| theme().border)
                .child(
                    rail()
                        .child(
                            icon_button(
                                Lucide::Search,
                                tr("build_view.filter"),
                                move || controls.searching(),
                                move || controls.toggle_find(),
                            )
                            .test_id("build-filter"),
                        )
                        .child(
                            icon_button(
                                Lucide::TextWrap,
                                tr("profiles.wrap"),
                                move || wrap.get(),
                                move || controls.toggle_wrap(),
                            )
                            .test_id("build-wrap"),
                        )
                        .child(
                            icon_button(
                                Lucide::ChevronsDown,
                                tr("profiles.end"),
                                move || controls.following(),
                                move || controls.end(),
                            )
                            .test_id("build-end"),
                        )
                        .child(
                            icon_button(Lucide::Copy, tr("build_view.copy"), || false, copy)
                                .disabled(move || shown.with(Vec::is_empty))
                                .test_id("build-copy"),
                        )
                        .child(
                            icon_button(Lucide::Eraser, tr("panels.build_clear"), || false, clear)
                                .disabled(move || source.with(Vec::is_empty))
                                .test_id("build-clear"),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_test_summaries_follow_the_result_before_the_counts() {
        for passed in [0, 2] {
            assert_eq!(
                tone(&format!(
                    "test result: ok. {passed} passed; 0 failed; 0 ignored"
                )),
                Tone::Success
            );
        }
        assert_eq!(tone("test result: FAILED. 1 passed; 1 failed"), Tone::Error);
        assert_eq!(tone("error: test failed, to rerun pass --lib"), Tone::Error);
    }
}
