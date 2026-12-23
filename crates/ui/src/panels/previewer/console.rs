//! The log belongs to the current preview, independently of build output.
mod stack;
use super::*;
use crate::controls::{FloatingMenuItem, show_floating_context_menu};
use crate::panels::console::selection::Selection;
use nsh_core::element::{KeyOptions, after_render, on_key_with};
use regex::{Regex, RegexBuilder};
use std::path::PathBuf;

const DRAIN: usize = 128;

#[derive(Clone, Copy)]
pub(super) struct Log {
    lines: Signal<Vec<String>>,
    pub visible: Signal<bool>,
    selected: Signal<Option<usize>>,
}
impl Log {
    pub fn new() -> Self {
        Self {
            lines: signal(Vec::new()),
            visible: signal(false),
            selected: signal(None),
        }
    }
    pub fn toggle(self) {
        self.visible.update(|v| *v = !*v)
    }
    pub fn append(self, index: usize, line: String) {
        let mut selected = self.selected.get_untracked();
        self.lines.update(|lines| {
            if lines.len() >= 1000 {
                lines.drain(..DRAIN);
                selected = selected.and_then(|line| line.checked_sub(DRAIN));
            }
            lines.push(format!("[{}] {line}", index + 1));
        });
        if self.selected.get_untracked() != selected {
            self.selected.set(selected);
        }
    }
    pub fn clear(self) {
        self.lines.set(Vec::new());
        self.selected.set(None);
    }
    pub fn select(self, line: Option<usize>) {
        self.selected.set(line);
    }
    pub fn selected(self) -> Option<usize> {
        self.selected.get()
    }
}

fn compile(term: &str, regex: bool) -> Result<Option<Regex>, regex::Error> {
    (regex && !term.is_empty())
        .then(|| RegexBuilder::new(term).size_limit(2 * 1024 * 1024).build())
        .transpose()
}

fn visible_lines(
    lines: &[String],
    plain: &str,
    matcher: Option<&Regex>,
    filter: bool,
) -> Vec<usize> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| {
            if filter
                && !(line.contains("JSApp")
                    || line.contains("JSAPP")
                    || line.contains("Console")
                    || line.contains("] at ")
                    || line.contains("Uncaught")
                    || line.contains("Stacktrace")
                    || line.contains("Error")
                    || line.contains("ERROR"))
            {
                return false;
            }
            matcher.map_or_else(
                || line.to_lowercase().contains(plain),
                |re| re.is_match(line),
            )
        })
        .map(|(index, _)| index)
        .collect()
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

fn stack_navigation(log: Log, parsed: &stack::Parsed, visible: &[usize]) -> Option<Navigation> {
    let visible_line = |line: usize| visible.binary_search(&line).is_ok();
    let (owner, position) = match log.selected() {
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

fn focus_target(log: Log, target: &Target) {
    log.select(Some(target.line_index));
    store::open_diagnostic_location(target.path.clone(), target.line, target.column);
}

fn step_frame(log: Log, navigation: Memo<Option<Navigation>>, previous: bool) {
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
        focus_target(log, &target);
    }
}

fn activate_line(log: Log, line: usize) {
    log.select(Some(line));
    let frame = log.lines.with_untracked(|lines| {
        let parsed = stack::Parsed::parse(lines);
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

pub(super) fn footer(log: Log) -> impl IntoElement {
    let term = signal(String::new());
    let regex = signal(false);
    let wrap = signal(true);
    let filter = signal(false);
    let follow = signal(true);
    let output = element_ref();
    let root = element_ref();
    let card = element_ref();
    let query = element_ref();
    let focused = signal(false);
    root.on_focus_in(move || focused.set(true));
    root.on_focus_out(move || focused.set(false));

    let matcher = signal_with((String::new(), Ok(None)), SignalEquals::Never);
    effect(move || {
        let input = term.get();
        matcher.set((input.to_lowercase(), compile(&input, regex.get())));
    });
    let regex_error = computed(move || matcher.with(|(_, compiled)| compiled.is_err()));
    let visible = computed(move || {
        if regex_error.get() {
            return Vec::new();
        }
        matcher.with(|(plain, compiled)| match compiled {
            Ok(re) => log
                .lines
                .with(|lines| visible_lines(lines, plain, re.as_ref(), filter.get())),
            Err(_) => Vec::new(),
        })
    });
    let result = computed(move || {
        if regex_error.get() {
            return nsh_core::t!("device_tools.regex_error");
        }
        let ids = visible.get();
        log.lines.with(|lines| {
            ids.iter()
                .filter_map(|&index| lines.get(index).map(String::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
    });
    let parsed = computed(move || log.lines.with(|lines| stack::Parsed::parse(lines)));
    let navigation = computed(move || {
        let parsed = parsed.get();
        let visible = visible.get();
        let _ = log.selected();
        stack_navigation(log, &parsed, &visible)
    });
    let can_previous = move || {
        navigation.with(|state| state.as_ref().is_some_and(|state| state.previous.is_some()))
    };
    let can_next =
        move || navigation.with(|state| state.as_ref().is_some_and(|state| state.next.is_some()));

    effect(move || {
        if log.visible.get() {
            let options = KeyOptions {
                when: nsh_core::keymap::When::Always,
                ..Default::default()
            };
            on_key_with("ctrl+alt+up", options, move |_| {
                step_frame(log, navigation, true)
            });
            on_key_with("ctrl+alt+down", options, move |_| {
                step_frame(log, navigation, false)
            });
        }
    });
    let escape = KeyOptions {
        when: nsh_core::keymap::When::Always,
        over_focused: nsh_core::keymap::OverFocused::Always,
        ..Default::default()
    };
    effect(move || {
        if focused.get() && log.visible.get() {
            on_key_with("escape", escape, move |_| {
                if term.with_untracked(|value| !value.is_empty()) {
                    term.set(String::new());
                    after_render(move || card.focus());
                } else if log.selected.get_untracked().is_some() {
                    log.select(None);
                } else {
                    log.select(None);
                    log.toggle();
                }
            });
        }
    });

    view()
        .element_ref(&root)
        .flex_col()
        .w_full()
        .flex_shrink_0()
        .border_t_1()
        .border_color(|| theme().border)
        .bg(|| theme().sidebar)
        .child(
            view()
                .h(px(30.))
                .w_full()
                .px_1()
                .flex_row()
                .items_center()
                .child(
                    button()
                        .flex_1()
                        .min_w(px(0.))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .px_1p5()
                        .rounded(px(4.))
                        .h(px(24.))
                        .hover(|s| s.bg(|| theme().accent))
                        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                        .on_press(move || log.toggle())
                        .child(lucide_icon(
                            move || {
                                if log.visible.get() {
                                    Lucide::ChevronDown
                                } else {
                                    Lucide::ChevronRight
                                }
                            },
                            13.,
                            || color(theme().muted_foreground),
                        ))
                        .child(lucide_icon(Lucide::Terminal, 14., || {
                            color(theme().muted_foreground)
                        }))
                        .child(
                            text(tr("panels.preview_logs"))
                                .truncate()
                                .text_size(px(12.))
                                .text_color(|| theme().foreground),
                        ),
                )
                .child(when(
                    move || log.visible.get(),
                    move || {
                        view()
                            .flex_row()
                            .child(
                                icon_button(
                                    Lucide::ArrowUp,
                                    tr("panels.preview_stack_up"),
                                    || false,
                                    move || step_frame(log, navigation, true),
                                )
                                .test_id("preview.stack-previous")
                                .disabled(move || !can_previous()),
                            )
                            .child(
                                icon_button(
                                    Lucide::ArrowDown,
                                    tr("panels.preview_stack_down"),
                                    || false,
                                    move || step_frame(log, navigation, false),
                                )
                                .test_id("preview.stack-next")
                                .disabled(move || !can_next()),
                            )
                            .child(icon_button(
                                Lucide::Funnel,
                                tr("profiles.filter"),
                                move || filter.get(),
                                move || filter.update(|v| *v = !*v),
                            ))
                            .child(icon_button(
                                Lucide::TextWrap,
                                tr("profiles.wrap"),
                                move || wrap.get(),
                                move || wrap.update(|v| *v = !*v),
                            ))
                            .child(icon_button(
                                Lucide::ChevronsDown,
                                tr("profiles.end"),
                                move || follow.get(),
                                move || {
                                    follow.set(true);
                                    output.scroll_to_end(false)
                                },
                            ))
                            .child(icon_button(
                                Lucide::Eraser,
                                tr("profiles.clear"),
                                || false,
                                move || log.clear(),
                            ))
                            .child(icon_button(
                                Lucide::Minus,
                                tr("tab_menu.close"),
                                || false,
                                move || log.toggle(),
                            ))
                    },
                )),
        )
        .child(when(
            move || log.visible.get(),
            move || {
                let selection = Selection::new();
                let context = move |event: &ContextMenuEvent| {
                    let mut items = Vec::new();
                    if let Some(item) = selection.action() {
                        items.push(item);
                    }
                    let value = result.get_untracked();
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
                        move || step_frame(log, navigation, true),
                    ));
                    items.push(FloatingMenuItem::action(
                        Some(Lucide::ArrowDown),
                        nsh_core::t!("panels.preview_stack_down"),
                        None,
                        state.as_ref().is_none_or(|state| state.next.is_none()),
                        move || step_frame(log, navigation, false),
                    ));
                    show_floating_context_menu(event.page_position, items);
                };
                view()
                    .h(px(180.))
                    .w_full()
                    .flex_col()
                    .bg(|| theme().card)
                    .element_ref(&card)
                    .focusable(true)
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .p_1()
                            .w_full()
                            .child(
                                text_field()
                                    .element_ref(&query)
                                    .min_w(px(0.))
                                    .flex_1()
                                    .test_id("preview.log-query")
                                    .placeholder(crate::i18n::tr_string("panels.preview_search"))
                                    .value(move || term.get())
                                    .on_change(move |s: &str| term.set(s.to_string())),
                            )
                            .child(crate::controls::option_checkbox(
                                "profiles.regex",
                                move || regex.get(),
                                move |v| regex.set(v),
                            )),
                    )
                    .child(
                        scroll()
                            .test_id("preview.log-scroll")
                            .w_full()
                            .min_h(px(0.))
                            .flex_1()
                            .element_ref(&output)
                            .on_scroll(move |e: &nsh_core::element::ScrollEvent| {
                                follow.set(
                                    e.offset.y + e.size.height + px(4.) >= e.content_size.height,
                                )
                            })
                            .child(
                                view()
                                    .w_full()
                                    .px_2()
                                    .on_layout(move |_: &Bounds<Points>| {
                                        if follow.get_untracked() {
                                            output.scroll_to_end(false)
                                        }
                                    })
                                    .child(dynamic(move || {
                                        let wrapped = wrap.get();
                                        let area = selection
                                            .area(view().flex_col())
                                            .on_context_menu(context);
                                        let content = view()
                                            .test_id("preview.log-text")
                                            .flex_col()
                                            .child(when(
                                                move || regex_error.get(),
                                                || {
                                                    text(move || {
                                                        nsh_core::t!("device_tools.regex_error")
                                                    })
                                                    .font_family("monospace")
                                                    .text_size(px(11.))
                                                    .text_color(|| theme().destructive)
                                                },
                                            ))
                                            .child(each(
                                                move || visible.get(),
                                                |line| *line,
                                                move |row, _| {
                                                    let line = row.get_untracked();
                                                    let value = move || {
                                                        log.lines.with(|lines| {
                                                            lines
                                                                .get(line)
                                                                .cloned()
                                                                .unwrap_or_default()
                                                        })
                                                    };
                                                    let is_frame = move || {
                                                        parsed.with(|parsed| {
                                                            parsed
                                                                .line_frame
                                                                .get(line)
                                                                .copied()
                                                                .flatten()
                                                                .is_some()
                                                        })
                                                    };
                                                    let active =
                                                        move || log.selected.get() == Some(line);
                                                    let body = text(value)
                                                        .font_family("monospace")
                                                        .text_size(px(11.))
                                                        .text_color(move || {
                                                            if regex_error.get() {
                                                                theme().destructive
                                                            } else if is_frame() {
                                                                crate::theme::link()
                                                            } else {
                                                                theme().foreground
                                                            }
                                                        });
                                                    let row = view()
                                                        .test_id(&format!(
                                                            "preview.log-line-{line}"
                                                        ))
                                                        .flex_row()
                                                        .items_center()
                                                        .px_1()
                                                        .rounded(px(2.))
                                                        .style_when(active, |s| {
                                                            s.bg(|| theme().primary.opacity(0.16))
                                                        })
                                                        .hover(|s| s.bg(|| theme().accent))
                                                        .on_press(move |_: &PressEvent| {
                                                            after_render(move || card.focus());
                                                            activate_line(log, line);
                                                        });
                                                    if wrapped {
                                                        row.w_full()
                                                            .child(body.w_full())
                                                            .into_element()
                                                    } else {
                                                        row.child(body.whitespace_nowrap())
                                                            .into_element()
                                                    }
                                                },
                                            ));
                                        if wrapped {
                                            area.w_full().child(content.w_full()).into_element()
                                        } else {
                                            scroll()
                                                .test_id("preview.log-horizontal")
                                                .horizontal()
                                                .w_full()
                                                .child(
                                                    area.flex_shrink_0()
                                                        .child(content.flex_shrink_0()),
                                                )
                                                .into_element()
                                        }
                                    })),
                            ),
                    )
            },
        ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn log_patterns_are_bounded_and_literal_search_does_not_compile() {
        let large = r"(?:\w{500}){100}";
        assert!(super::compile(large, true).is_err());
        assert!(super::compile(large, false).unwrap().is_none());
        assert!(
            super::compile(r"Console\s+\d+", true)
                .unwrap()
                .unwrap()
                .is_match("Console 12")
        );
    }
}
