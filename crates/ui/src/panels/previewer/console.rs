//! The persistent PreviewerLog tool window. Logs, failure reason and filtering
//! stay in the project store so closing or switching tools keeps the output.
mod stack;
use super::*;
use crate::controls::{FloatingMenuItem, show_floating_context_menu};
use crate::panels::console::selection::Selection;
use nsh_core::element::{KeyOptions, after_render, on_key_with};
use regex::{Regex, RegexBuilder};
use std::path::PathBuf;

fn compile(term: &str, regex: bool) -> Result<Option<Regex>, regex::Error> {
    (regex && !term.is_empty())
        .then(|| RegexBuilder::new(term).size_limit(2 * 1024 * 1024).build())
        .transpose()
}

fn system_line(line: &str) -> bool {
    line.contains("JSApp")
        || line.contains("JSAPP")
        || line.contains("Console")
        || line.contains("] at ")
        || line.contains("Uncaught")
        || line.contains("Stacktrace")
        || line.contains("Error")
        || line.contains("ERROR")
}

fn matches(line: &str, plain: &str, matcher: Option<&Regex>, filter: bool) -> bool {
    if filter && !system_line(line) {
        return false;
    }
    matcher.map_or_else(
        || line.to_lowercase().contains(plain),
        |re| re.is_match(line),
    )
}

fn copy_text(rows: Memo<Vec<SharedString>>) {
    let text = rows.with(|rows| visible_text(rows));
    if !text.is_empty() {
        crate::panels::console::copy(text);
    }
}

fn visible_text(rows: &[SharedString]) -> String {
    let mut out = String::new();
    if let Some(failure) = store::preview::failure() {
        out.push_str(&store::preview::failure_summary(&failure));
    }
    if !rows.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(
            &rows
                .iter()
                .map(SharedString::as_str)
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    line_index: usize,
    path: PathBuf,
    line: u32,
    column: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Navigation {
    previous: Option<Target>,
    next: Option<Target>,
}

fn resolve_frame(frame: &stack::Frame) -> Option<Target> {
    let path = store::hilog::resolve_source(&frame.path)?;
    Some(Target {
        line_index: frame.line_index,
        path,
        line: frame.line,
        column: frame.column,
    })
}

fn navigable(stack: &stack::Stack, visible: &[usize]) -> Vec<(usize, Target)> {
    stack
        .frames
        .iter()
        .enumerate()
        .filter(|(_, frame)| visible.binary_search(&frame.line_index).is_ok())
        .filter_map(|(index, frame)| resolve_frame(frame).map(|target| (index, target)))
        .collect()
}

fn build_navigation(frames: Vec<(usize, Target)>, position: Option<usize>) -> Option<Navigation> {
    if frames.is_empty() {
        return None;
    }
    let (previous, next) = match position {
        Some(position) => (
            position.checked_sub(1),
            (position + 1 < frames.len()).then_some(position + 1),
        ),
        // No frame is focused yet: Up enters at the outermost frame and Down
        // at the current innermost frame.
        None => (Some(frames.len() - 1), Some(0)),
    };
    Some(Navigation {
        previous: previous.map(|index| frames[index].1.clone()),
        next: next.map(|index| frames[index].1.clone()),
    })
}

fn stack_navigation(
    selected: Signal<Option<usize>>,
    parsed: &stack::Parsed,
    visible: &[usize],
) -> Option<Navigation> {
    let visible_line = |line: usize| visible.binary_search(&line).is_ok();
    let (owner, position) = match selected.get_untracked() {
        Some(line) => {
            if !visible_line(line) {
                return None;
            }
            let owner = parsed.line_stack.get(line).copied().flatten()?;
            if let Some(frame_index) = parsed.line_frame.get(line).copied().flatten() {
                let frame = parsed.stacks.get(owner)?.frames.get(frame_index)?;
                resolve_frame(frame)?;
                let position = navigable(&parsed.stacks[owner], visible)
                    .iter()
                    .position(|(_, target)| target.line_index == line)?;
                (owner, Some(position))
            } else {
                (owner, None)
            }
        }
        None => {
            let owner = parsed
                .stacks
                .iter()
                .enumerate()
                .rev()
                .find_map(|(index, stack)| {
                    (!navigable(stack, visible).is_empty()).then_some(index)
                })?;
            (owner, None)
        }
    };
    let frames = navigable(&parsed.stacks[owner], visible);
    build_navigation(frames, position)
}

fn focus_target(selected: Signal<Option<usize>>, target: &Target) {
    selected.set(Some(target.line_index));
    store::open_diagnostic_location(target.path.clone(), target.line, target.column);
}

fn step_frame(
    selected: Signal<Option<usize>>,
    navigation: Memo<Option<Navigation>>,
    previous: bool,
) {
    let target = navigation.with_untracked(|state| {
        state.as_ref().and_then(|state| {
            if previous {
                state.previous.clone()
            } else {
                state.next.clone()
            }
        })
    });
    if let Some(target) = target {
        focus_target(selected, &target);
    }
}

fn activate_line(selected: Signal<Option<usize>>, rows: Memo<Vec<SharedString>>, line: usize) {
    selected.set(Some(line));
    let frame = rows.with_untracked(|rows| {
        let parsed = stack::Parsed::parse(rows);
        let owner = parsed.line_stack.get(line).copied().flatten()?;
        let index = parsed.line_frame.get(line).copied().flatten()?;
        Some(parsed.stacks.get(owner)?.frames.get(index)?.clone())
    });
    let Some(frame) = frame else {
        return;
    };
    if let Some(path) = store::hilog::resolve_source(&frame.path) {
        store::open_diagnostic_location(path, frame.line, frame.column);
    } else {
        store::set_status_custom(format!(
            "{} · {}",
            nsh_core::t!("device_tools.no_source"),
            frame.path
        ));
    }
}

fn log_row(index: usize, value: SharedString, wrap: bool) -> AnyElement {
    let raw = value.to_string();
    let lower = raw.to_ascii_lowercase();
    let error = lower.contains("error")
        || lower.contains("failed")
        || lower.contains("exception")
        || lower.contains("uncaught");
    let mut label = text("")
        .font_family("monospace")
        .text_size(px(11.))
        .text_color(move || {
            if error {
                theme().destructive
            } else {
                theme().foreground
            }
        });
    if let Some((span, link)) = crate::store::hilog::location_range(&raw) {
        let start = span.start;
        let end = span.end;
        if start > 0 {
            label = label.child(text(raw[..start].to_owned()));
        }
        label = label.child(
            text(raw[start..end].to_owned())
                .text_color(crate::theme::link)
                .underline()
                .cursor_pointer()
                .on_press(move |_: &PressEvent| crate::store::hilog::jump(&link)),
        );
        if end < raw.len() {
            label = label.child(text(raw[end..].to_owned()));
        }
    } else {
        label = label.child(text(raw));
    }
    let label = if wrap {
        label.w_full()
    } else {
        label.whitespace_nowrap()
    };
    view()
        .test_id(&format!("preview.log-row-{index}"))
        .w_full()
        .min_w(px(0.))
        .px_2()
        .py_0p5()
        .items_start()
        .child(label)
        .into_element()
}

fn stack_row(
    line: usize,
    value: SharedString,
    wrap: bool,
    selected: Signal<Option<usize>>,
    parsed: Memo<stack::Parsed>,
    log_focus: ElementRef,
    rows: Memo<Vec<SharedString>>,
) -> AnyElement {
    let raw = value.to_string();
    let is_frame = parsed.with(|parsed| parsed.line_frame.get(line).copied().flatten().is_some());
    let lower = raw.to_ascii_lowercase();
    let error = lower.contains("error")
        || lower.contains("failed")
        || lower.contains("exception")
        || lower.contains("uncaught");
    let mut label = text("")
        .font_family("monospace")
        .text_size(px(11.))
        .text_color(move || {
            if is_frame {
                crate::theme::link()
            } else if error {
                theme().destructive
            } else {
                theme().foreground
            }
        });
    if is_frame {
        label = label.child(text(raw));
    } else if let Some((span, link)) = crate::store::hilog::location_range(&raw) {
        let start = span.start;
        let end = span.end;
        if start > 0 {
            label = label.child(text(raw[..start].to_owned()));
        }
        label = label.child(
            text(raw[start..end].to_owned())
                .text_color(crate::theme::link)
                .underline()
                .cursor_pointer()
                .on_press(move |_: &PressEvent| crate::store::hilog::jump(&link)),
        );
        if end < raw.len() {
            label = label.child(text(raw[end..].to_owned()));
        }
    } else {
        label = label.child(text(raw));
    }
    let label = if wrap {
        label.w_full()
    } else {
        label.whitespace_nowrap()
    };
    let active = move || selected.get() == Some(line);
    view()
        .test_id(&format!("preview.log-line-{line}"))
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .px_2()
        .py_0p5()
        .style_when(active, |s| s.bg(|| theme().primary.opacity(0.16)))
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move |_: &PressEvent| {
            after_render(move || log_focus.focus());
            activate_line(selected, rows, line);
        })
        .child(label)
        .into_element()
}

fn failure_section() -> impl IntoElement {
    when(
        move || store::preview::failure().is_some(),
        move || {
            let failure = move || store::preview::failure();
            let title = move || {
                failure()
                    .map(|f| {
                        SharedString::from(nsh_core::t!(store::preview::failure_title_key(f.kind)))
                    })
                    .unwrap_or_default()
            };
            let reason = move || {
                failure()
                    .map(|f| store::preview::failure_reason(&f))
                    .unwrap_or_default()
            };
            let hint = move || {
                failure()
                    .and_then(|f| store::preview::failure_hint_key(f.kind))
                    .map(|key| SharedString::from(nsh_core::t!(key)))
            };
            view()
                .test_id("preview-log.failure")
                .w_full()
                .flex_col()
                .gap_1()
                .px_2()
                .py_1p5()
                .bg(|| theme().destructive.opacity(0.08))
                .border_b_1()
                .border_color(|| theme().destructive)
                .child(
                    view()
                        .flex_row()
                        .items_start()
                        .gap_1p5()
                        .child(lucide_icon(Lucide::TriangleExclamationPoint, 14., || {
                            color(theme().destructive)
                        }))
                        .child(
                            view()
                                .flex_col()
                                .flex_1()
                                .min_w(px(0.))
                                .gap_0p5()
                                .child(
                                    text(title)
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(|| theme().foreground),
                                )
                                .child(
                                    text(reason)
                                        .test_id("preview-log.reason")
                                        .text_size(px(12.))
                                        .text_color(|| theme().foreground),
                                )
                                .child(when(
                                    move || hint().is_some(),
                                    move || {
                                        text(move || hint().unwrap_or_default())
                                            .text_size(px(11.))
                                            .text_color(|| theme().muted_foreground)
                                    },
                                )),
                        ),
                )
                .child(dynamic(move || {
                    let details = store::preview::failure()
                        .map(|failure| failure.details)
                        .unwrap_or_default();
                    view()
                        .w_full()
                        .flex_col()
                        .children(
                            details
                                .into_iter()
                                .enumerate()
                                .map(|(index, line)| log_row(index, line.into(), true)),
                        )
                        .into_element()
                }))
        },
    )
}

pub(super) fn panel() -> impl IntoElement {
    let term = signal(String::new());
    let regex = signal(false);
    let wrap = signal(true);
    let filter = signal(false);
    let follow = signal(true);
    let output = element_ref();
    let query_field = element_ref();
    let log_focus = element_ref();
    let selection = Selection::new();
    let selected = signal(None::<usize>);
    let rows = computed(store::preview::rows);
    let matcher = signal_with((String::new(), Ok(None)), SignalEquals::Never);
    effect(move || {
        let input = term.get();
        matcher.set((input.to_lowercase(), compile(&input, regex.get())));
    });
    let visible_indices = computed(move || {
        rows.with(|lines| {
            matcher.with(|(plain, compiled)| match compiled {
                Ok(re) => lines
                    .iter()
                    .enumerate()
                    .filter(|(_, line)| matches(line, plain, re.as_ref(), filter.get()))
                    .map(|(index, _)| index)
                    .collect::<Vec<_>>(),
                Err(_) => Vec::new(),
            })
        })
    });
    let filtered = computed(move || {
        let indices = visible_indices.get();
        rows.with(|lines| {
            indices
                .iter()
                .filter_map(|&index| lines.get(index).cloned())
                .collect::<Vec<_>>()
        })
    });
    let parsed = computed(move || rows.with(|lines| stack::Parsed::parse(lines)));
    let navigation = computed(move || {
        let parsed = parsed.get();
        let visible = visible_indices.get();
        let _ = selected.get();
        stack_navigation(selected, &parsed, &visible)
    });
    let can_previous = move || {
        navigation.with(|state| state.as_ref().is_some_and(|state| state.previous.is_some()))
    };
    let can_next =
        move || navigation.with(|state| state.as_ref().is_some_and(|state| state.next.is_some()));
    let query_focused = signal(false);
    query_field.on_focus_in(move || query_focused.set(true));
    query_field.on_focus_out(move || query_focused.set(false));
    let focused = signal(false);
    effect(move || {
        if query_focused.get() {
            on_key_with(
                "escape",
                KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    for_focus: true,
                    ..Default::default()
                },
                move |_| {
                    term.set(String::new());
                    log_focus.focus();
                },
            );
        }
    });
    effect(move || {
        let _ = navigation.get();
        let options = KeyOptions {
            when: nsh_core::keymap::When::Always,
            ..Default::default()
        };
        on_key_with("ctrl+alt+up", options, move |_| {
            step_frame(selected, navigation, true)
        });
        on_key_with(
            "ctrl+alt+down",
            KeyOptions {
                when: nsh_core::keymap::When::Always,
                ..Default::default()
            },
            move |_| step_frame(selected, navigation, false),
        );
    });
    effect(move || {
        if focused.get() {
            on_key_with(
                "escape",
                KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    over_focused: nsh_core::keymap::OverFocused::Always,
                    ..Default::default()
                },
                move |_| {
                    if term.with_untracked(|value| !value.is_empty()) {
                        term.set(String::new());
                        after_render(move || log_focus.focus());
                    } else if selected.get_untracked().is_some() {
                        selected.set(None);
                    } else {
                        selected.set(None);
                        store::toggle_bottom_panel();
                    }
                },
            );
        }
    });
    let rows_empty = move || rows.with(Vec::is_empty);
    log_focus.on_focus_in(move || focused.set(true));
    log_focus.on_focus_out(move || focused.set(false));
    view()
        .test_id("preview-log")
        .size_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex_col()
        .bg(|| theme().card)
        .focusable(true)
        .element_ref(&log_focus)
        .child(
            crate::panels::tool_header()
                .child(crate::panels::panel_title(
                    crate::store::BottomTab::PreviewerLog,
                ))
                .child(view().flex_1())
                .child(
                    icon_button(
                        Lucide::Copy,
                        tr("panels.preview_copy_log"),
                        || false,
                        move || copy_text(filtered),
                    )
                    .test_id("preview-log.copy")
                    .disabled(move || {
                        store::preview::failure().is_none() && filtered.with(Vec::is_empty)
                    }),
                )
                .child(
                    icon_button(
                        Lucide::ArrowUp,
                        tr("panels.preview_stack_up"),
                        || false,
                        move || step_frame(selected, navigation, true),
                    )
                    .test_id("preview.stack-previous")
                    .disabled(move || !can_previous()),
                )
                .child(
                    icon_button(
                        Lucide::ArrowDown,
                        tr("panels.preview_stack_down"),
                        || false,
                        move || step_frame(selected, navigation, false),
                    )
                    .test_id("preview.stack-next")
                    .disabled(move || !can_next()),
                )
                .child(
                    icon_button(
                        Lucide::RotateCw,
                        tr("panels.preview_retry"),
                        || false,
                        store::preview::retry,
                    )
                    .test_id("preview-log.retry")
                    .disabled(move || !store::preview::can_retry()),
                )
                .child(
                    icon_button(
                        Lucide::FileCode,
                        tr("panels.preview_open_source"),
                        || false,
                        store::preview::open_source,
                    )
                    .test_id("preview-log.source")
                    .disabled(move || !store::preview::can_open_source()),
                )
                .child(
                    icon_button(
                        Lucide::Settings,
                        tr("panels.preview_open_settings"),
                        || false,
                        store::open_sdk_settings,
                    )
                    .test_id("preview-log.settings"),
                )
                .child(crate::panels::hide_tool()),
        )
        .child(failure_section())
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .w_full()
                .border_b_1()
                .border_color(|| theme().border)
                .bg(|| theme().sidebar)
                .child(
                    text_field()
                        .element_ref(&query_field)
                        .min_w(px(0.))
                        .flex_1()
                        .test_id("preview.log-query")
                        .placeholder(crate::i18n::tr_string("panels.preview_search"))
                        .value(move || term.get())
                        .on_change(move |value: &str| term.set(value.to_string())),
                )
                .child(crate::controls::option_checkbox(
                    "profiles.regex",
                    move || regex.get(),
                    move |value| regex.set(value),
                ))
                .child(
                    icon_button(
                        Lucide::Funnel,
                        tr("profiles.filter"),
                        move || filter.get(),
                        move || filter.update(|value| *value = !*value),
                    )
                    .test_id("preview-log.filter"),
                )
                .child(
                    icon_button(
                        Lucide::TextWrap,
                        tr("profiles.wrap"),
                        move || wrap.get(),
                        move || wrap.update(|value| *value = !*value),
                    )
                    .test_id("preview-log.wrap"),
                )
                .child(
                    icon_button(
                        Lucide::ChevronsDown,
                        tr("profiles.end"),
                        move || follow.get(),
                        move || {
                            follow.set(true);
                            output.scroll_to_end(false);
                        },
                    )
                    .test_id("preview-log.end"),
                )
                .child(
                    icon_button(
                        Lucide::Eraser,
                        tr("profiles.clear"),
                        || false,
                        store::preview::clear,
                    )
                    .test_id("preview-log.clear")
                    .disabled(rows_empty),
                ),
        )
        .child(
            scroll()
                .test_id("preview.log-scroll")
                .w_full()
                .min_h(px(0.))
                .flex_1()
                .element_ref(&output)
                .on_scroll(move |event: &nsh_core::element::ScrollEvent| {
                    follow.set(
                        event.offset.y + event.size.height + px(4.) >= event.content_size.height,
                    )
                })
                .child(
                    view()
                        .test_id("preview.log-text")
                        .selectable(true)
                        .on_text_selection_change(
                            move |event: &nsh_core::element::TextSelectionEvent| {
                                selection.0.set(event.text.clone())
                            },
                        )
                        .on_context_menu(move |event: &ContextMenuEvent| {
                            let mut items = Vec::new();
                            if let Some(item) = selection.action() {
                                items.push(item);
                            }
                            let value = filtered.with(|rows| visible_text(rows));
                            if !value.is_empty() {
                                items.push(FloatingMenuItem::action(
                                    Some(Lucide::Copy),
                                    nsh_core::t!("build_view.copy"),
                                    None,
                                    false,
                                    move || {
                                        drop(set_clipboard_text(value.clone()));
                                    },
                                ));
                            }
                            items.push(FloatingMenuItem::divider());
                            let state = navigation.get_untracked();
                            items.push(FloatingMenuItem::action(
                                Some(Lucide::ArrowUp),
                                nsh_core::t!("panels.preview_stack_up"),
                                None,
                                state.as_ref().is_none_or(|state| state.previous.is_none()),
                                move || step_frame(selected, navigation, true),
                            ));
                            items.push(FloatingMenuItem::action(
                                Some(Lucide::ArrowDown),
                                nsh_core::t!("panels.preview_stack_down"),
                                None,
                                state.as_ref().is_none_or(|state| state.next.is_none()),
                                move || step_frame(selected, navigation, false),
                            ));
                            show_floating_context_menu(event.page_position, items);
                        })
                        .w_full()
                        .min_w(px(0.))
                        .on_layout(move |_: &Bounds<Points>| {
                            if follow.get_untracked() {
                                output.scroll_to_end(false);
                            }
                        })
                        .child(dynamic(move || {
                            let visible = visible_indices.get();
                            let wrap_now = wrap.get();
                            let invalid = matcher.with(|(_, compiled)| compiled.is_err());
                            if invalid {
                                return text(tr("device_tools.regex_error")())
                                    .px_2()
                                    .py_1()
                                    .text_size(px(11.))
                                    .text_color(|| theme().destructive)
                                    .into_element();
                            }
                            if visible.is_empty() {
                                return when(
                                    move || store::preview::failure().is_none(),
                                    move || {
                                        text(tr("panels.preview_log_empty"))
                                            .p_3()
                                            .text_size(px(12.))
                                            .text_color(|| theme().muted_foreground)
                                    },
                                )
                                .into_element();
                            }
                            let mut body = view().flex_col().w_full();
                            for line in visible {
                                let row =
                                    rows.with(|rows| rows.get(line).cloned().unwrap_or_default());
                                body = body.child(stack_row(
                                    line, row, wrap_now, selected, parsed, log_focus, rows,
                                ));
                            }
                            if wrap_now {
                                body.w_full().into_element()
                            } else {
                                scroll()
                                    .horizontal()
                                    .test_id("preview.log-horizontal")
                                    .w_full()
                                    .child(body.flex_shrink_0())
                                    .into_element()
                            }
                        })),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::platform::Os;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use open_deveco_core::PreviewFailureKind;

    fn setup() {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::preview::reset();
    }

    #[component]
    fn Logs() -> impl IntoElement {
        setup();
        store::preview::append(0, "A long line ".repeat(45));
        store::preview::append(1, "Console error");
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(panel())
            .child(crate::controls::floating_context_menu_layer())
    }

    #[test]
    fn log_search_copy_and_horizontal_scrolling_share_the_filtered_output() -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Logs>());
        cfg.environment.os = Os::MacOs;
        cfg.viewport = Size::new(px(460.), px(420.));
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("id:preview.log-query")?;
        assert!(ui.screen().in_selectable_view("id:preview.log-text")?);
        ui.press("Soft-Wrap")?;
        ui.wait_for("id:preview.log-horizontal")?;
        ui.scroll("id:preview.log-horizontal", px(275.))?;
        ui.type_text("id:preview.log-query", "error")?;
        ui.wait_for("[2] Console error")?;
        assert!(ui.screen().in_selectable_view("id:preview.log-text")?);
        ui.right_click("id:preview.log-text")?;
        ui.press("Copy Visible Output")?;
        assert_eq!(ui.screen().clipboard(), Some("[2] Console error"));
        Ok(())
    }

    #[component]
    fn StackLogs() -> impl IntoElement {
        setup();
        store::preview::append(0, "Uncaught TypeError: first");
        store::preview::append(0, "Stacktrace:");
        store::preview::append(0, "  at render (active.ets:8:2)");
        store::preview::append(0, "  at build (inactive.rs:3:4)");
        store::preview::append(0, "plain debug line");
        store::preview::append(1, "Uncaught RangeError: second");
        store::preview::append(1, "Stacktrace:");
        store::preview::append(1, "  at click (active.ets:12:5)");
        store::preview::append(1, "  at tap (inactive.rs:7:1)");
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(text(move || {
                format!(
                    "file={:?} pos={:?} status={}",
                    store::active_file_index(),
                    store::editor_cursor_pos(),
                    store::status_message()
                )
            }))
            .child(panel())
            .child(crate::controls::floating_context_menu_layer())
    }

    fn start_stack_logs() -> Headless {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<StackLogs>());
        cfg.environment.os = Os::MacOs;
        cfg.viewport = Size::new(px(480.), px(420.));
        Headless::start(cfg).unwrap()
    }

    #[test]
    fn stack_navigation_stays_with_the_selected_exception_and_respects_boundaries()
    -> Result<(), String> {
        let mut ui = start_stack_logs();
        ui.wait_for("id:preview.log-line-8")?;
        let previous = "id:preview.stack-previous";
        let next = "id:preview.stack-next";
        assert!(ui.screen().enabled(previous)?);
        assert!(ui.screen().enabled(next)?);

        ui.press(next)?;
        ui.wait_for("file=Some(0) pos=(12, 5) status=active.ets:12:5")?;
        assert!(!ui.screen().enabled(previous)?);
        assert!(ui.screen().enabled(next)?);
        ui.press(next)?;
        ui.wait_for("file=Some(1) pos=(7, 1) status=inactive.rs:7:1")?;
        assert!(ui.screen().enabled(previous)?);
        assert!(!ui.screen().enabled(next)?);
        ui.press(previous)?;
        ui.wait_for("file=Some(0) pos=(12, 5) status=active.ets:12:5")?;

        ui.press("id:preview.log-line-2")?;
        ui.wait_for("file=Some(0) pos=(8, 2) status=active.ets:8:2")?;
        assert!(!ui.screen().enabled(previous)?);
        assert!(ui.screen().enabled(next)?);
        ui.press_key("ctrl+alt+down")?;
        ui.wait_for("file=Some(1) pos=(3, 4) status=inactive.rs:3:4")?;
        assert!(!ui.screen().enabled(next)?);
        ui.press_key("ctrl+alt+up")?;
        ui.wait_for("file=Some(0) pos=(8, 2) status=active.ets:8:2")?;
        Ok(())
    }

    #[test]
    fn stack_navigation_follows_filtering_clearing_and_unlocatable_lines() -> Result<(), String> {
        let mut ui = start_stack_logs();
        ui.wait_for("id:preview.log-line-8")?;
        let previous = "id:preview.stack-previous";
        let next = "id:preview.stack-next";
        ui.press("id:preview.log-line-2")?;
        ui.wait_for("file=Some(0) pos=(8, 2) status=active.ets:8:2")?;
        assert!(ui.screen().enabled(next)?);

        ui.type_text("id:preview.log-query", "second")?;
        ui.wait_for_gone("id:preview.log-line-2", Duration::from_secs(1))?;
        assert!(!ui.screen().enabled(previous)?);
        assert!(!ui.screen().enabled(next)?);
        ui.clear("id:preview.log-query")?;
        ui.wait_for("id:preview.log-line-2")?;

        ui.press("id:preview.log-line-4")?;
        assert!(!ui.screen().enabled(previous)?);
        assert!(!ui.screen().enabled(next)?);

        ui.press("id:preview-log.clear")?;
        ui.wait_for_gone("id:preview.log-line-2", Duration::from_secs(1))?;
        assert!(!ui.screen().enabled(previous)?);
        assert!(!ui.screen().enabled(next)?);
        Ok(())
    }

    #[test]
    fn escape_clears_stack_selection_and_returns_to_the_log() -> Result<(), String> {
        let mut ui = start_stack_logs();
        ui.wait_for("id:preview.log-line-2")?;
        ui.press("id:preview.log-line-2")?;
        ui.wait_for("file=Some(0) pos=(8, 2) status=active.ets:8:2")?;
        assert!(!ui.screen().enabled("id:preview.stack-previous")?);

        ui.press_key("escape")?;
        for _ in 0..300 {
            if ui.screen().enabled("id:preview.stack-previous")?
                && ui.screen().enabled("id:preview.stack-next")?
            {
                break;
            }
            ui.next_change(Duration::from_millis(20))?;
        }
        assert!(ui.screen().enabled("id:preview.stack-previous")?);
        assert!(ui.screen().enabled("id:preview.stack-next")?);
        Ok(())
    }

    #[component]
    fn Failure() -> impl IntoElement {
        setup();
        let entry = store::current_project_root().join("README.md");
        store::preview::record_entry_failure(
            &entry,
            open_deveco_core::PreviewEntryProblem::NotModuleFile,
        );
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(panel())
            .child(crate::controls::floating_context_menu_layer())
    }

    #[test]
    fn non_module_failure_shows_reason_and_actions() -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Failure>());
        cfg.environment.os = Os::MacOs;
        cfg.viewport = Size::new(px(620.), px(420.));
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("id:preview-log.failure")?;
        assert!(
            ui.screen()
                .texts()
                .iter()
                .any(|text| text.contains("README.md"))
        );
        assert!(ui.screen().enabled("id:preview-log.copy")?);
        assert!(ui.screen().enabled("id:preview-log.retry")?);
        assert!(ui.screen().enabled("id:preview-log.source")?);
        assert!(ui.screen().enabled("id:preview-log.settings")?);
        ui.press("id:preview-log.copy")?;
        assert!(
            ui.screen()
                .clipboard()
                .is_some_and(|text| text.contains("README.md"))
        );
        ui.press("id:preview-log.clear")?;
        ui.wait_for("id:preview-log.failure")?;
        assert!(ui.screen().enabled("id:preview-log.copy")?);
        Ok(())
    }

    #[component]
    fn Empty() -> impl IntoElement {
        setup();
        view().w_full().h_full().flex_col().child(panel())
    }

    #[test]
    fn empty_log_disables_unavailable_actions_and_escape_cancels_search() -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Empty>());
        cfg.environment.os = Os::MacOs;
        cfg.viewport = Size::new(px(520.), px(360.));
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("id:preview-log")?;
        assert!(!ui.screen().enabled("id:preview-log.copy")?);
        assert!(!ui.screen().enabled("id:preview-log.retry")?);
        assert!(!ui.screen().enabled("id:preview-log.source")?);
        assert!(ui.screen().enabled("id:preview-log.settings")?);
        assert!(!ui.screen().enabled("id:preview-log.clear")?);
        ui.type_text("id:preview.log-query", "missing")?;
        assert_eq!(
            ui.screen().input_text("id:preview.log-query")?,
            Some("missing")
        );
        ui.press_key("escape")?;
        assert_eq!(ui.screen().input_text("id:preview.log-query")?, Some(""));
        Ok(())
    }

    #[component]
    fn Retry() -> impl IntoElement {
        setup();
        let outcome = signal(String::new());
        let entry = store::current_project_root().join("entry/src/main/ets/pages/Index.ets");
        store::preview::record_failure(open_deveco_core::PreviewFailure {
            kind: PreviewFailureKind::Compile,
            message: "Hvigor PreviewBuild: ArkTS error".into(),
            entry_file: Some(entry.clone()),
            details: vec!["ArkTS error at Index.ets:4:2".into()],
        });
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .test_id("retry-run")
                    .on_press(move || {
                        store::preview::retry();
                        outcome.set(
                            store::preview::take_request()
                                .map(|(path, _)| path.display().to_string())
                                .unwrap_or_default(),
                        );
                    })
                    .child(text("Retry")),
            )
            .child(text(move || outcome.get()))
    }

    #[test]
    fn retry_requests_the_failed_entry_and_opens_previewer() -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Retry>());
        cfg.environment.os = Os::MacOs;
        cfg.viewport = Size::new(px(520.), px(220.));
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("id:retry-run")?;
        ui.press("id:retry-run")?;
        ui.wait_for("text:/Index\\.ets/")?;
        Ok(())
    }
}
