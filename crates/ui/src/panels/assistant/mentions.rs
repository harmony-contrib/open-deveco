use super::*;
use crate::controls::{icon_button, popup_key};
use ai::mentions::{self as model, Choice, LiveBuffer, Source, SymbolNotice};

const ROW_HEIGHT: f32 = 26.;
// Fit all seven @ categories, including the gaps, padding and border.
const PICKER_HEIGHT: f32 = ROW_HEIGHT * 7. + 2. * 6. + 2. * (4. + 1.);

fn warning_badge_key(notice: SymbolNotice) -> &'static str {
    if notice.truncated {
        "ai.symbol_capped_badge"
    } else {
        "ai.symbol_fallback_badge"
    }
}

fn warning_hint_text(notice: SymbolNotice) -> String {
    let mut parts = Vec::new();
    if notice.fallback {
        parts.push(nsh_core::t!("ai.symbol_fallback_hint"));
    }
    if notice.truncated {
        parts.push(nsh_core::t!("ai.symbol_capped_hint"));
    }
    parts.join(" ")
}

fn module_pill(test_id: String, name: String) -> View {
    view()
        .test_id(&test_id)
        .flex_shrink_0()
        .px_1()
        .py_0p5()
        .rounded(px(3.))
        .bg(|| theme().secondary)
        .child(
            text(name)
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().secondary_foreground),
        )
}

fn warning_pill(test_id: String, notice: SymbolNotice) -> Text {
    text(tr(warning_badge_key(notice)))
        .test_id(&test_id)
        .flex_shrink_0()
        .px_1()
        .py_0p5()
        .rounded(px(3.))
        .bg(|| theme().destructive.opacity(0.12))
        .text_size(px(10.5))
        .text_color(|| theme().destructive)
}

fn unsaved_pill(test_id: String, active: impl Fn() -> bool + 'static) -> View {
    view()
        .test_id(&test_id)
        .flex_shrink_0()
        .px_1()
        .py_0p5()
        .rounded(px(3.))
        .bg(move || {
            if active() {
                theme().background.opacity(0.92)
            } else {
                crate::theme::warning().opacity(0.14)
            }
        })
        .child(
            text(tr("ai.unsaved_buffer_badge"))
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(crate::theme::warning),
        )
}

fn item_tooltip_text(
    item: &model::Item,
    live: Option<&LiveBuffer>,
    is_failed: bool,
    perm_blocked: Option<&'static str>,
) -> Option<String> {
    let mut sections = Vec::new();
    if let Some(tool) = perm_blocked {
        sections.push(nsh_core::t!("ai.mcp_tool_disabled_chip_hint", tool = tool));
    } else if is_failed {
        sections.push(nsh_core::t!("ai.attachment_failed_hint"));
    }
    if let Some(module) = &item.module {
        sections.push(format!(
            "{}\n{}",
            nsh_core::t!("ai.symbol_module", name = module.as_str()),
            item.title
        ));
    }
    if let Some(notice) = item.notice {
        sections.push(warning_hint_text(notice));
    }
    match live {
        Some(LiveBuffer::Ready(snippet)) => {
            sections.push(nsh_core::t!("ai.unsaved_buffer_hint"));
            let preview = snippet.lines().take(12).collect::<Vec<_>>().join("\n");
            if !preview.is_empty() {
                sections.push(preview);
            }
        }
        Some(LiveBuffer::TooLarge) => {
            sections.push(nsh_core::t!("ai.unsaved_buffer_hint"));
            sections.push(nsh_core::t!("agent.too_large"));
        }
        Some(LiveBuffer::Invalid) => {
            sections.push(nsh_core::t!("ai.unsaved_buffer_hint"));
            sections.push(nsh_core::t!("agent.unavailable"));
        }
        None => {}
    }
    if let Source::Text(snippet) = &item.source {
        let preview = snippet.lines().take(12).collect::<Vec<_>>().join("\n");
        if !preview.is_empty() {
            sections.push(preview);
        }
    }
    (!sections.is_empty()).then(|| sections.join("\n\n"))
}

pub(super) fn attachments() -> impl IntoElement {
    let items =
        computed(|| chat().with(|s| (s.attachments.clone(), s.failed_attachment_id.clone())));
    let mcp_gate = computed(|| {
        (
            model::blocked_mcp_tool_for_kind("file"),
            model::blocked_mcp_tool_for_kind("folder"),
        )
    });
    let expanded_id: Signal<Option<String>> = signal(None);
    dynamic(move || {
        let _ = mcp_gate.get();
        let (entries, failed_id) = items.get();
        if entries.is_empty() {
            return vec![];
        }
        let expanded = expanded_id.get();
        let mut chips = row().w_full().flex_wrap().gap_1();
        let mut active_preview: Option<(usize, model::Item, String, bool)> = None;
        for (i, item) in entries.into_iter().enumerate() {
            let item_id = item.id.clone();
            let title = item.title.clone();
            let remove_id = item_id.clone();
            let perm_blocked = model::blocked_mcp_tool(&item.source);
            let live_state = match &item.source {
                Source::File(path) if perm_blocked.is_none() => model::live_file_state(path),
                _ => None,
            };
            let is_unsaved = live_state.is_some();
            let live_issue = match &live_state {
                Some(LiveBuffer::TooLarge) => Some("agent.too_large"),
                Some(LiveBuffer::Invalid) => Some("agent.unavailable"),
                _ => None,
            };
            let is_failed = failed_id.as_deref() == Some(item_id.as_str());
            let has_error = is_failed || live_issue.is_some() || perm_blocked.is_some();
            let preview_text = if perm_blocked.is_some() {
                None
            } else {
                match &item.source {
                    Source::Text(snippet) => Some(snippet.clone()),
                    Source::File(_) => match &live_state {
                        Some(LiveBuffer::Ready(snippet)) => Some(snippet.clone()),
                        _ => None,
                    },
                    _ => None,
                }
            };
            let is_expanded = expanded.as_deref() == Some(item_id.as_str());
            if is_expanded && let Some(snippet) = &preview_text {
                active_preview = Some((i, item.clone(), snippet.clone(), is_unsaved));
            }
            let tip = item_tooltip_text(&item, live_state.as_ref(), is_failed, perm_blocked);
            let mut chip_btn = button()
                .test_id(&format!("assistant-attachment-chip-{i}"))
                .accessibility_label(title.clone())
                .on_press(move || {
                    if expanded_id.with_untracked(|cur| cur.as_deref() == Some(&remove_id)) {
                        expanded_id.set(None);
                    }
                    chat().update(|s| {
                        s.attachments.retain(|entry| entry.id != remove_id);
                        if s.failed_attachment_id.as_deref() == Some(&remove_id) {
                            s.failed_attachment_id = None;
                            s.error.clear();
                        }
                    });
                })
                .max_w(relative(1.))
                .min_w(px(0.))
                .flex_shrink(1.0)
                .flex_row()
                .items_center()
                .gap_1()
                .px_2()
                .py_1()
                .rounded(px(6.))
                .border_1()
                .border_color(move || {
                    if has_error {
                        theme().destructive.opacity(0.65)
                    } else {
                        theme().border.opacity(0.0)
                    }
                })
                .bg(move || {
                    if has_error {
                        theme().destructive.opacity(0.12)
                    } else {
                        theme().muted
                    }
                })
                .cursor_pointer()
                .disabled(ai::busy)
                .hover(move |s| {
                    if has_error {
                        s.bg(|| theme().destructive.opacity(0.20))
                    } else {
                        s.bg(|| theme().accent)
                    }
                });
            if let Some(module_name) = item.module.clone() {
                chip_btn = chip_btn.child(module_pill(
                    format!("assistant-attachment-module-{i}"),
                    module_name,
                ));
            }
            chip_btn = chip_btn.child(
                text(title)
                    .text_size(px(12.))
                    .text_color(|| theme().foreground)
                    .min_w(px(0.))
                    .flex_shrink(1.0)
                    .truncate(),
            );
            if let Some(tip_text) = tip {
                chip_btn = chip_btn.tooltip(crate::controls::hint_tooltip(move || {
                    SharedString::from(tip_text.clone())
                }));
            }
            if let Some(notice) = item.notice {
                chip_btn = chip_btn.child(warning_pill(
                    format!("assistant-attachment-warning-{i}"),
                    notice,
                ));
            }
            if is_unsaved {
                chip_btn = chip_btn.child(unsaved_pill(
                    format!("assistant-attachment-unsaved-{i}"),
                    || false,
                ));
            }
            if let Some(tool) = perm_blocked {
                chip_btn = chip_btn.child(
                    text(move || nsh_core::t!("ai.mcp_tool_disabled_badge", tool = tool))
                        .test_id(&format!("assistant-attachment-perm-error-{i}"))
                        .flex_shrink_0()
                        .px_1()
                        .py_0p5()
                        .rounded(px(3.))
                        .bg(|| theme().destructive.opacity(0.14))
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(|| theme().destructive),
                );
            } else if let Some(issue_key) = live_issue {
                chip_btn = chip_btn.child(
                    text(tr(issue_key))
                        .test_id(&format!("assistant-attachment-live-error-{i}"))
                        .flex_shrink_0()
                        .px_1()
                        .py_0p5()
                        .rounded(px(3.))
                        .bg(|| theme().destructive.opacity(0.12))
                        .text_size(px(10.5))
                        .text_color(|| theme().destructive),
                );
            } else if is_failed {
                chip_btn = chip_btn.child(
                    text(tr("agent.failed"))
                        .test_id(&format!("assistant-attachment-failed-{i}"))
                        .flex_shrink_0()
                        .px_1()
                        .py_0p5()
                        .rounded(px(3.))
                        .bg(|| theme().destructive.opacity(0.14))
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(|| theme().destructive),
                );
            }
            chip_btn = chip_btn.child(lucide_icon(Lucide::X, 12., || {
                color(theme().muted_foreground)
            }));

            let mut entry_row = row()
                .max_w(relative(1.))
                .items_center()
                .gap_0p5()
                .child(chip_btn);
            if preview_text.is_some() {
                let toggle_id = item_id;
                entry_row = entry_row.child(
                    icon_button(
                        Lucide::Eye,
                        tr("ai.preview_attachment"),
                        move || is_expanded,
                        move || {
                            expanded_id.update(|cur| {
                                if cur.as_deref() == Some(&toggle_id) {
                                    *cur = None;
                                } else {
                                    *cur = Some(toggle_id.clone());
                                }
                            });
                        },
                    )
                    .flex_shrink_0()
                    .test_id(&format!("assistant-attachment-inspect-{i}")),
                );
            }
            chips = chips.child(entry_row);
        }
        let mut container = col().w_full().gap_1().child(chips);
        if let Some((i, item, snippet, is_unsaved)) = active_preview {
            let mut header_row = row().w_full().items_center().gap_1();
            if let Some(module_name) = item.module.clone() {
                header_row = header_row.child(module_pill(
                    format!("assistant-attachment-preview-module-{i}"),
                    module_name,
                ));
            }
            header_row = header_row
                .child(
                    text(item.title)
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(|| theme().foreground),
                )
                .child(
                    icon_button(
                        Lucide::X,
                        tr("ai.close"),
                        || false,
                        move || {
                            expanded_id.set(None);
                        },
                    )
                    .test_id(&format!("assistant-attachment-preview-close-{i}")),
                );
            let mut preview_card = col()
                .test_id(&format!("assistant-attachment-preview-{i}"))
                .w_full()
                .gap_1()
                .p_2()
                .rounded(px(6.))
                .border_1()
                .border_color(|| theme().border)
                .bg(|| theme().card)
                .child(header_row);
            if is_unsaved {
                preview_card = preview_card.child(
                    row()
                        .test_id(&format!("assistant-attachment-preview-unsaved-{i}"))
                        .w_full()
                        .items_start()
                        .gap_1p5()
                        .px_2()
                        .py_1()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(|| crate::theme::warning().opacity(0.35))
                        .bg(|| crate::theme::warning().opacity(0.10))
                        .child(lucide_icon(Lucide::Pencil, 12., || {
                            color(crate::theme::warning())
                        }))
                        .child(
                            text(tr("ai.unsaved_buffer_hint"))
                                .flex_1()
                                .min_w(px(0.))
                                .whitespace_normal()
                                .text_size(px(11.))
                                .text_color(crate::theme::warning),
                        ),
                );
            }
            if let Some(notice) = item.notice {
                preview_card = preview_card.child(
                    row()
                        .test_id(&format!("assistant-attachment-preview-warning-{i}"))
                        .w_full()
                        .items_start()
                        .gap_1p5()
                        .px_2()
                        .py_1()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(|| theme().destructive.opacity(0.35))
                        .bg(|| theme().destructive.opacity(0.10))
                        .child(lucide_icon(Lucide::TriangleExclamationPoint, 12., || {
                            color(theme().destructive)
                        }))
                        .child(
                            text(warning_hint_text(notice))
                                .flex_1()
                                .min_w(px(0.))
                                .whitespace_normal()
                                .text_size(px(11.))
                                .text_color(|| theme().destructive),
                        ),
                );
            }
            preview_card = preview_card.child(
                scroll().w_full().max_h(px(140.)).child(
                    text(snippet)
                        .w_full()
                        .whitespace_normal()
                        .text_size(px(11.5))
                        .text_color(|| theme().foreground),
                ),
            );
            container = container.child(preview_card);
        }
        vec![container.into_element()]
    })
}

fn step_enabled_choice(enabled: &[usize], current: Option<usize>, forward: bool) -> Option<usize> {
    if enabled.is_empty() {
        return None;
    }
    let pos = current
        .and_then(|idx| enabled.iter().position(|&item| item == idx))
        .unwrap_or(0);
    let next_pos = if forward {
        (pos + 1) % enabled.len()
    } else {
        (pos + enabled.len() - 1) % enabled.len()
    };
    enabled.get(next_pos).copied()
}

fn permission_notice_banner(tool: &'static str) -> View {
    row()
        .test_id("assistant-choices-permission")
        .w_full()
        .items_start()
        .gap_1p5()
        .px_2()
        .py_1p5()
        .border_b_1()
        .border_color(|| theme().border)
        .bg(|| theme().destructive.opacity(0.08))
        .child(lucide_icon(Lucide::TriangleExclamationPoint, 12., || {
            color(theme().destructive)
        }))
        .child(
            text(move || model::permission_error_for_tool(tool))
                .flex_1()
                .min_w(px(0.))
                .whitespace_normal()
                .text_size(px(11.5))
                .text_color(|| theme().destructive),
        )
}

pub(super) fn picker(input: ElementRef, context_open: Signal<bool>) -> impl IntoElement {
    let prompt = computed(|| chat().with(|c| c.prompt.clone()));
    let mcp_gate = computed(|| {
        (
            model::blocked_mcp_tool_for_kind("file"),
            model::blocked_mcp_tool_for_kind("folder"),
        )
    });
    let focused = signal(false);
    input.on_focus_in(move || focused.set(true));
    input.on_focus_out(move || focused.set(false));
    let dismissed = signal(false);
    effect(move || {
        prompt.get();
        dismissed.set(false);
    });
    dynamic(move || {
        let _ = mcp_gate.get();
        let value = prompt.get();
        if context_open.get()
            || !focused.get()
            || dismissed.get()
            || model::suffix(&value).is_none()
        {
            return vec![];
        }
        popup_key("escape", move || dismissed.set(true));
        let choices = untracked(|| model::choices(&value));
        let len = choices.len();
        if len == 0 {
            if let Some(tool) = untracked(|| model::blocked_kind_in_prompt(&value)) {
                return vec![
                    col()
                        .w_full()
                        .test_id("assistant-choices")
                        .border_1()
                        .border_color(|| theme().border)
                        .bg(|| theme().popover)
                        .child(permission_notice_banner(tool))
                        .into_element(),
                ];
            }
            return vec![
                muted(tr(if value.ends_with("@docs ") {
                    "agent.api_query"
                } else {
                    "agent.no_matches"
                }))
                .into_element(),
            ];
        }
        let enabled_indices: Vec<usize> = choices
            .iter()
            .enumerate()
            .filter_map(|(i, choice)| choice.blocked_tool().is_none().then_some(i))
            .collect();
        let selected = signal(enabled_indices.first().copied());
        let nav_forward = enabled_indices.clone();
        popup_key("down", move || {
            selected.update(|cur| *cur = step_enabled_choice(&nav_forward, *cur, true));
        });
        let nav_backward = enabled_indices;
        popup_key("up", move || {
            selected.update(|cur| *cur = step_enabled_choice(&nav_backward, *cur, false));
        });
        let targeted_blocked = choices
            .iter()
            .filter_map(Choice::blocked_tool)
            .collect::<Vec<_>>();
        let banner_tool = if targeted_blocked.len() == choices.len() {
            targeted_blocked.first().copied()
        } else {
            untracked(|| model::blocked_kind_in_prompt(&value))
        };
        let choices = stored(choices);
        let choose = move |i: usize| {
            if let Some(item) = choices.with(|items| items.get(i).cloned())
                && item.blocked_tool().is_none()
            {
                model::pick(&item);
                input.focus();
            }
        };
        popup_key("enter", move || {
            if let Some(i) = selected.get_untracked() {
                choose(i);
            }
        });
        popup_key("tab", move || {
            if let Some(i) = selected.get_untracked() {
                choose(i);
            }
        });
        let mut menu = col().gap_0p5().p_1();
        for (i, choice) in choices.with(|items| items.clone()).into_iter().enumerate() {
            let blocked_tool = choice.blocked_tool();
            let (title, module, notice, is_unsaved, tip) = match choice {
                Choice::Category(kind) => (format!("@{kind}"), None, None, false, None),
                Choice::BlockedCategory { kind, tool } => (
                    format!("@{kind}"),
                    None,
                    None,
                    false,
                    Some(model::permission_error_for_tool(tool)),
                ),
                Choice::Command(task) => (
                    model::COMMANDS
                        .into_iter()
                        .find(|(_, t)| *t == task)
                        .unwrap()
                        .0
                        .to_owned(),
                    None,
                    None,
                    false,
                    None,
                ),
                Choice::PluginCommand(spec) => {
                    let tip = if !spec.tooltip_text.is_empty() {
                        Some(spec.tooltip_text)
                    } else if !spec.description.is_empty() {
                        Some(spec.description)
                    } else {
                        None
                    };
                    (
                        format!("/{}", spec.name),
                        spec.requires_argument
                            .then(|| nsh_core::t!("ai.plugin_slash_arg_suffix")),
                        None,
                        false,
                        tip,
                    )
                }
                Choice::SlashArgument { completion, .. } => {
                    (completion.label, None, None, false, None)
                }
                Choice::Attach(item) => {
                    let live = match &item.source {
                        Source::File(path) => model::live_file_state(path),
                        _ => None,
                    };
                    let tip = item_tooltip_text(&item, live.as_ref(), false, None);
                    (item.title, item.module, item.notice, live.is_some(), tip)
                }
                Choice::BlockedAttach { item, tool } => (
                    item.title,
                    item.module,
                    item.notice,
                    false,
                    Some(model::permission_error_for_tool(tool)),
                ),
            };
            let item = element_ref();
            effect(move || {
                if blocked_tool.is_none() && selected.get() == Some(i) {
                    item.reveal(Default::default())
                }
            });
            let mut row_btn = button()
                .element_ref(&item)
                .test_id(&format!("assistant-choice-{i}"))
                .focusable(false)
                .disabled(blocked_tool.is_some())
                .selected(move || blocked_tool.is_none() && selected.get() == Some(i))
                .accessibility_label(title.clone())
                .on_press(move || {
                    if blocked_tool.is_none() {
                        choose(i);
                    }
                })
                .w_full()
                .h(px(ROW_HEIGHT))
                .px_2()
                .flex_row()
                .items_center()
                .justify_start()
                .gap_1()
                .rounded(px(4.))
                .bg(move || {
                    if blocked_tool.is_some() {
                        theme().popover.opacity(0.0)
                    } else {
                        crate::controls::item_background(selected.get() == Some(i), false)
                    }
                });
            if blocked_tool.is_none() {
                row_btn = row_btn.cursor_pointer().hover(|s| s.bg(|| theme().accent));
            }
            if let Some(module_name) = module {
                row_btn = row_btn.child(module_pill(
                    format!("assistant-choice-module-{i}"),
                    module_name,
                ));
            }
            row_btn = row_btn.child(
                text(title)
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(move || {
                        if blocked_tool.is_some() {
                            theme().muted_foreground
                        } else if selected.get() == Some(i) {
                            theme().sidebar_primary_foreground
                        } else {
                            theme().foreground
                        }
                    }),
            );
            if let Some(tip_text) = tip {
                row_btn = row_btn.tooltip(crate::controls::hint_tooltip(move || {
                    SharedString::from(tip_text.clone())
                }));
            }
            if let Some(tool) = blocked_tool {
                row_btn = row_btn.child(
                    text(move || nsh_core::t!("ai.mcp_tool_disabled_badge", tool = tool))
                        .test_id(&format!("assistant-choice-disabled-{i}"))
                        .flex_shrink_0()
                        .px_1()
                        .py_0p5()
                        .rounded(px(3.))
                        .bg(|| theme().destructive.opacity(0.12))
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(|| theme().destructive),
                );
            } else {
                if let Some(notice) = notice {
                    row_btn = row_btn.child(warning_pill(
                        format!("assistant-choice-warning-{i}"),
                        notice,
                    ));
                }
                if is_unsaved {
                    row_btn = row_btn.child(unsaved_pill(
                        format!("assistant-choice-unsaved-{i}"),
                        move || selected.get() == Some(i),
                    ));
                }
            }
            menu = menu.child(row_btn);
        }
        let mut container = col()
            .w_full()
            .test_id("assistant-choices")
            .border_1()
            .border_color(|| theme().border)
            .bg(|| theme().popover);
        if let Some(tool) = banner_tool {
            container = container.child(permission_notice_banner(tool));
        }
        container = container.child(scroll().w_full().max_h(px(PICKER_HEIGHT)).child(menu));
        vec![container.into_element()]
    })
}
