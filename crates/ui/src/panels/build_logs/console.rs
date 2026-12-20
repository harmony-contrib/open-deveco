use super::*;
use crate::{
    controls::{FloatingMenuItem, show_floating_context_menu, text_field},
    i18n::diagnostic_message,
    icons::Tone,
};

fn detail(m: Model, lines: Vec<SharedString>) -> Vec<SharedString> {
    let summary = m.summary.get();
    match m.selection.get() {
        Selection::Issue(i) if m.tree.get() => {
            if let Some(d) = summary.diagnostics.get(i) {
                return vec![
                    format!("{}:{}:{}", d.file.display(), d.line, d.column).into(),
                    diagnostic_message(d).into(),
                ];
            }
        }
        Selection::Task(i) if m.tree.get() => {
            if let Some(task) = summary.tasks.get(i) {
                let name = super::super::analyzer::task_name(task);
                let mut result = vec![format!("{name}   {} ms", task.elapsed_ms).into()];
                result.extend(lines.into_iter().filter(|s| s.contains(&name)));
                return result;
            }
        }
        _ => {}
    }
    lines
}

fn tone(line: &str) -> Tone {
    let lower = line.to_ascii_lowercase();
    if lower.contains("error") || lower.contains("failed") {
        Tone::Error
    } else if lower.contains("warn") {
        Tone::Warning
    } else if lower.contains("build success") {
        Tone::Success
    } else {
        Tone::Neutral
    }
}

fn body(lines: &[SharedString], wrap: bool) -> AnyElement {
    let mut block = text("")
        .test_id("build-log-text")
        .text_size(px(12.5))
        .font_family("monospace")
        .text_color(|| theme().foreground);
    let mut group = String::new();
    let mut current = Tone::Neutral;
    for (i, line) in lines.iter().enumerate() {
        let color = tone(line);
        if i > 0 {
            group.push('\n');
        }
        if color != current {
            if !group.is_empty() {
                block = block.child(
                    text(std::mem::take(&mut group)).text_color(move || current_color(current)),
                );
            }
            current = color;
        }
        group.push_str(line);
    }
    block = block.child(text(group).text_color(move || current_color(current)));
    if wrap {
        block.w_full().into_element()
    } else {
        scroll()
            .horizontal()
            .w_full()
            .child(block.flex_shrink_0().whitespace_nowrap())
            .into_element()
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
    let log = element_ref();
    let follow = signal(true);
    let find = signal(false);
    let query = signal(String::new());
    let version = computed(move || output::version(m.page));
    let source = computed(move || {
        version.get();
        untracked(move || output::lines(m.page))
    });
    let shown = computed(move || {
        let mut lines = detail(m, source.get());
        if find.get() {
            let needle = query.get().to_lowercase();
            if !needle.is_empty() {
                lines.retain(|s| s.to_lowercase().contains(&needle));
            }
        }
        lines
    });
    let clear = move || {
        store::clear_output_logs();
        m.selection.set(Selection::Root);
    };
    // Clipboard actions must not feed their own output back into the log.
    let copy = move || {
        let value = shown.with(|lines| {
            lines
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        });
        drop(set_clipboard_text(value));
    };
    let toggle_find = move || find.update(|v| *v = !*v);
    let toggle_wrap = move || wrap.update(|v| *v = !*v);
    let scroll_end = move || {
        follow.set(true);
        log.scroll_to_end(false);
    };
    let build_menu = move || {
        vec![
            FloatingMenuItem::action(
                Some(Lucide::Copy),
                nsh_core::t!("build_view.copy"),
                None,
                shown.with(Vec::is_empty),
                copy,
            ),
            FloatingMenuItem::action(
                Some(Lucide::Search),
                nsh_core::t!("build_view.filter"),
                None,
                false,
                toggle_find,
            ),
            FloatingMenuItem::action(
                Some(Lucide::TextWrap),
                nsh_core::t!("profiles.wrap"),
                None,
                false,
                toggle_wrap,
            ),
            FloatingMenuItem::action(
                Some(Lucide::ChevronsDown),
                nsh_core::t!("profiles.end"),
                None,
                false,
                scroll_end,
            ),
            FloatingMenuItem::divider(),
            FloatingMenuItem::action(
                Some(Lucide::Eraser),
                nsh_core::t!("panels.build_clear"),
                None,
                source.with(Vec::is_empty),
                clear,
            ),
            FloatingMenuItem::action(
                Some(Lucide::Gauge),
                nsh_core::t!("analysis.build"),
                None,
                false,
                analysis::show,
            ),
        ]
    };
    view()
        .test_id("build-console")
        .flex_row()
        .h_full()
        .w_full()
        .min_w(px(0.))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .flex_col()
                .child(when(
                    move || find.get(),
                    move || {
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .p_1()
                            .border_b_1()
                            .border_color(|| theme().border)
                            .child(
                                text_field()
                                    .test_id("build-filter-field")
                                    .flex_1()
                                    .min_w(px(0.))
                                    .auto_focus(true)
                                    .placeholder(crate::i18n::tr_string("build_view.filter"))
                                    .value(move || query.get())
                                    .on_change(move |s: &str| query.set(s.to_string())),
                            )
                            .child(icon_button(
                                Lucide::X,
                                tr("tab_menu.close"),
                                || false,
                                move || find.set(false),
                            ))
                    },
                ))
                .child(
                    scroll()
                        .element_ref(&log)
                        .w_full()
                        .flex_1()
                        .min_h(px(0.))
                        .on_scroll(move |e: &nsh_core::element::ScrollEvent| {
                            follow
                                .set(e.offset.y + e.size.height + px(4.) >= e.content_size.height);
                        })
                        .on_context_menu(move |ev: &ContextMenuEvent| {
                            show_floating_context_menu(ev.page_position, build_menu());
                        })
                        .child(
                            view()
                                .selectable(true)
                                .w_full()
                                .px_3()
                                .py_1p5()
                                .on_context_menu(move |ev: &ContextMenuEvent| {
                                    show_floating_context_menu(ev.page_position, build_menu());
                                })
                                .on_layout(move |_: &Bounds<Points>| {
                                    if follow.get_untracked() {
                                        log.scroll_to_end(false);
                                    }
                                })
                                .child(dynamic(move || {
                                    shown.with(|lines| body(lines, wrap.get()))
                                })),
                        ),
                ),
        )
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
                                move || find.get(),
                                toggle_find,
                            )
                            .test_id("build-filter"),
                        )
                        .child(
                            icon_button(
                                Lucide::TextWrap,
                                tr("profiles.wrap"),
                                move || wrap.get(),
                                toggle_wrap,
                            )
                            .test_id("build-wrap"),
                        )
                        .child(
                            icon_button(
                                Lucide::ChevronsDown,
                                tr("profiles.end"),
                                move || follow.get(),
                                scroll_end,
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
