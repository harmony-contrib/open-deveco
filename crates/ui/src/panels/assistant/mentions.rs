use super::*;
use crate::controls::{popup_key, popup_selection};
use ai::mentions::{self as model, Choice};

const ROW_HEIGHT: f32 = 26.;
// Fit all seven @ categories, including the gaps, padding and border.
const PICKER_HEIGHT: f32 = ROW_HEIGHT * 7. + 2. * 6. + 2. * (4. + 1.);

pub(super) fn attachments() -> impl IntoElement {
    let titles = computed(|| {
        chat().with(|s| {
            s.attachments
                .iter()
                .map(|i| i.title.clone())
                .collect::<Vec<_>>()
        })
    });
    dynamic(move || {
        let items = titles.get();
        if items.is_empty() {
            return vec![];
        }
        let mut chips = row().w_full().flex_wrap();
        for title in items {
            let target = title.clone();
            chips = chips.child(
                button()
                    .accessibility_label(title.clone())
                    .on_press(move || {
                        chat().update(|s| s.attachments.retain(|item| item.title != target))
                    })
                    .max_w(relative(1.))
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded(px(6.))
                    .bg(|| theme().muted)
                    .cursor_pointer()
                    .hover(|s| s.bg(|| theme().accent))
                    .child(
                        text(title)
                            .text_size(px(12.))
                            .text_color(|| theme().foreground)
                            .min_w(px(0.))
                            .truncate(),
                    )
                    .child(lucide_icon(Lucide::X, 12., || {
                        color(theme().muted_foreground)
                    })),
            );
        }
        vec![chips.into_element()]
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
            let title = match choice {
                Choice::Category(kind) => format!("@{kind}"),
                Choice::Command(task) => model::COMMANDS
                    .into_iter()
                    .find(|(_, t)| *t == task)
                    .unwrap()
                    .0
                    .to_owned(),
                Choice::Attach(item) => item.title,
            };
            let item = element_ref();
            effect(move || {
                if i == selected.get() {
                    item.reveal(Default::default())
                }
            });
            menu = menu.child(
                button()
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
                    .cursor_pointer()
                    .rounded(px(4.))
                    .bg(move || crate::controls::item_background(i == selected.get(), false))
                    .hover(|s| s.bg(|| theme().accent))
                    .child(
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
                    ),
            );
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
