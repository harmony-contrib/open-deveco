use super::*;
use crate::controls::{icon_button, popup_key, popup_selection};
use ai::mentions::{self as model, Choice, Source, SymbolNotice};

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

fn item_tooltip_text(item: &model::Item) -> Option<String> {
    let mut sections = Vec::new();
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
    if let Source::Text(snippet) = &item.source {
        let preview = snippet.lines().take(12).collect::<Vec<_>>().join("\n");
        if !preview.is_empty() {
            sections.push(preview);
        }
    }
    (!sections.is_empty()).then(|| sections.join("\n\n"))
}

pub(super) fn attachments() -> impl IntoElement {
    let items = computed(|| chat().with(|s| s.attachments.clone()));
    let expanded_id: Signal<Option<String>> = signal(None);
    dynamic(move || {
        let entries = items.get();
        if entries.is_empty() {
            return vec![];
        }
        let expanded = expanded_id.get();
        let mut chips = row().w_full().flex_wrap().gap_1();
        let mut active_preview: Option<(usize, model::Item, String)> = None;
        for (i, item) in entries.into_iter().enumerate() {
            let item_id = item.id.clone();
            let title = item.title.clone();
            let remove_id = item_id.clone();
            let preview_text = match &item.source {
                Source::Text(snippet) => Some(snippet.clone()),
                _ => None,
            };
            let is_expanded = expanded.as_deref() == Some(item_id.as_str());
            if is_expanded && let Some(snippet) = &preview_text {
                active_preview = Some((i, item.clone(), snippet.clone()));
            }
            let tip = item_tooltip_text(&item);
            let mut chip_btn = button()
                .test_id(&format!("assistant-attachment-chip-{i}"))
                .accessibility_label(title.clone())
                .on_press(move || {
                    if expanded_id.with_untracked(|cur| cur.as_deref() == Some(&remove_id)) {
                        expanded_id.set(None);
                    }
                    chat().update(|s| s.attachments.retain(|entry| entry.id != remove_id));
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
                .bg(|| theme().muted)
                .cursor_pointer()
                .hover(|s| s.bg(|| theme().accent));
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
        if let Some((i, item, snippet)) = active_preview {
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

pub(super) fn picker(input: ElementRef, context_open: Signal<bool>) -> impl IntoElement {
    let prompt = computed(|| chat().with(|c| c.prompt.clone()));
    let focused = signal(false);
    input.on_focus_in(move || focused.set(true));
    input.on_focus_out(move || focused.set(false));
    let dismissed = signal(false);
    effect(move || {
        prompt.get();
        dismissed.set(false);
    });
    dynamic(move || {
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
            return vec![
                muted(tr(if value.ends_with("@docs ") {
                    "agent.api_query"
                } else {
                    "agent.no_matches"
                }))
                .into_element(),
            ];
        }
        let selected = popup_selection(move || len);
        let choices = stored(choices);
        let choose = move |i: usize| {
            if let Some(item) = choices.with(|items| items.get(i).cloned()) {
                model::pick(&item);
                input.focus();
            }
        };
        popup_key("enter", move || choose(selected.get_untracked()));
        popup_key("tab", move || choose(selected.get_untracked()));
        let mut menu = col().gap_0p5().p_1();
        for (i, choice) in choices.with(|items| items.clone()).into_iter().enumerate() {
            let (title, module, notice, tip) = match choice {
                Choice::Category(kind) => (format!("@{kind}"), None, None, None),
                Choice::Command(task) => (
                    model::COMMANDS
                        .into_iter()
                        .find(|(_, t)| *t == task)
                        .unwrap()
                        .0
                        .to_owned(),
                    None,
                    None,
                    None,
                ),
                Choice::Attach(item) => {
                    let tip = item_tooltip_text(&item);
                    (item.title, item.module, item.notice, tip)
                }
            };
            let item = element_ref();
            effect(move || {
                if i == selected.get() {
                    item.reveal(Default::default())
                }
            });
            let mut row_btn = button()
                .element_ref(&item)
                .test_id(&format!("assistant-choice-{i}"))
                .focusable(false)
                .selected(move || i == selected.get())
                .accessibility_label(title.clone())
                .on_press(move || choose(i))
                .w_full()
                .h(px(ROW_HEIGHT))
                .px_2()
                .flex_row()
                .items_center()
                .justify_start()
                .gap_1()
                .cursor_pointer()
                .rounded(px(4.))
                .bg(move || crate::controls::item_background(i == selected.get(), false))
                .hover(|s| s.bg(|| theme().accent));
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
                        if i == selected.get() {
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
            if let Some(notice) = notice {
                row_btn = row_btn.child(warning_pill(
                    format!("assistant-choice-warning-{i}"),
                    notice,
                ));
            }
            menu = menu.child(row_btn);
        }
        vec![
            scroll()
                .w_full()
                .max_h(px(PICKER_HEIGHT))
                .test_id("assistant-choices")
                .border_1()
                .border_color(|| theme().border)
                .bg(|| theme().popover)
                .child(menu)
                .into_element(),
        ]
    })
}
