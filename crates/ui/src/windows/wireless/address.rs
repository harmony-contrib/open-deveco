use super::{connect, state};
use crate::controls::{
    button, field_frame, hint_tooltip, inline_input, item_background, item_color, lucide_icon,
};
use crate::i18n::tr;
use crate::icons::Lucide;
use nsh_base::theme;
use nsh_core::prelude::*;
use std::net::SocketAddr;

pub(super) fn parse(raw: &str) -> Result<SocketAddr, &'static str> {
    let raw = raw.trim();
    let (ip, port) = raw.rsplit_once(':').ok_or("wireless.invalid")?;
    if let Some((octet, _)) = ip.split_once('.')
        && !ip.starts_with('[')
        && octet.parse::<u32>().is_ok_and(|n| !(1..=233).contains(&n))
    {
        return Err("wireless.first_octet");
    }
    if !port.parse::<u16>().is_ok_and(|n| n >= 1025) {
        return Err("wireless.port");
    }
    let addr = raw.parse::<SocketAddr>().map_err(|_| "wireless.invalid")?;
    if addr.ip().is_unspecified() || addr.ip().is_multicast() {
        return Err("wireless.invalid");
    }
    Ok(addr)
}

#[derive(Clone, Copy)]
struct Picker {
    input: ElementRef,
    shown: Signal<bool>,
    index: Signal<Option<usize>>,
    matches: Memo<Vec<String>>,
}

impl Picker {
    fn dismiss(self) {
        self.shown.set(false);
        self.index.set(None);
    }
    fn choose(self, address: String) {
        state().update(|s| {
            s.address = address;
            s.error.clear();
        });
        self.dismiss();
        self.input.focus();
    }
    fn step(self, down: bool) {
        let n = self.matches.with_untracked(Vec::len);
        if n == 0 {
            return;
        }
        self.shown.set(true);
        self.index.update(|value| {
            *value = Some(match (*value, down) {
                (None, true) => 0,
                (None, false) => n - 1,
                (Some(i), true) => (i + 1) % n,
                (Some(i), false) => (i + n - 1) % n,
            });
        });
    }
    fn submit(self) {
        if let Some(i) = self.index.get_untracked()
            && let Some(addr) = self.matches.with_untracked(|rows| rows.get(i).cloned())
        {
            self.choose(addr);
        } else {
            self.dismiss();
            connect();
        }
    }
    fn suggestions(self, width: Signal<Points>) -> impl IntoElement {
        let empty = move || self.matches.with(Vec::is_empty);
        view()
            .w(move || width.get())
            .rounded(px(4.))
            .border_1()
            .border_color(|| theme().border)
            .bg(|| theme().popover)
            .shadow_md()
            .flex_col()
            .child(when(empty, || {
                view()
                    .w_full()
                    .h(px(32.))
                    .items_center()
                    .justify_center()
                    .child(
                        text(|| {
                            state().with(|s| {
                                tr(if s.address.is_empty() {
                                    "wireless.no_history"
                                } else {
                                    "wireless.no_match"
                                })()
                            })
                        })
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                    )
            }))
            .child(when(
                move || !empty(),
                move || {
                    scroll()
                        .w_full()
                        .h(move || px((self.matches.with(Vec::len).min(6) * 30) as f32))
                        .child(view().w_full().flex_col().child(dynamic(move || {
                            self.matches
                                .get()
                                .into_iter()
                                .enumerate()
                                .map(|(i, address)| {
                                    let active = move || self.index.get() == Some(i);
                                    let item = element_ref();
                                    effect(move || {
                                        if active() {
                                            item.reveal(Default::default());
                                        }
                                    });
                                    button()
                                        .element_ref(&item)
                                        .test_id(&format!("wireless.history-{i}"))
                                        .w_full()
                                        .h(px(30.))
                                        .px_2()
                                        .items_center()
                                        .flex_row()
                                        .selected(active)
                                        .bg(move || item_background(active(), false))
                                        .hover(|s| s.bg(move || item_background(active(), true)))
                                        .child(
                                            text(address.clone())
                                                .text_color(move || item_color(active()))
                                                .text_size(px(13.))
                                                .truncate(),
                                        )
                                        .on_press(move || self.choose(address.clone()))
                                        .into_element()
                                })
                                .collect::<Vec<_>>()
                        })))
                },
            ))
    }
}

pub(super) fn field() -> impl IntoElement {
    let group = element_ref();
    let anchor = element_ref();
    let width = signal(px(252.));
    let picker = Picker {
        input: element_ref(),
        shown: signal(false),
        index: signal(None),
        matches: computed(|| {
            state().with(|s| {
                s.recent
                    .iter()
                    .filter(|addr| addr.contains(s.address.trim()))
                    .cloned()
                    .collect()
            })
        }),
    };
    group.on_focus_in(move || picker.shown.set(true));
    group.on_focus_out(move || picker.dismiss());
    let error = computed(move || {
        if picker.shown.get() {
            return None;
        }
        state().with(|s| {
            if s.address.is_empty() {
                None
            } else {
                parse(&s.address).err()
            }
        })
    });
    view()
        .element_ref(&group)
        .flex_1()
        .max_w(px(252.))
        .min_w(px(0.))
        .child(
            field_frame()
                .element_ref(&anchor)
                .on_layout(move |b: &Bounds<Points>| width.set(b.size.width))
                .on_mouse_up(move |_: &nsh_core::MouseEvent| picker.shown.set(true))
                .w_full()
                .style_when(
                    move || error.get().is_some(),
                    |s| s.border_color(|| theme().destructive),
                )
                .child(
                    inline_input()
                        .test_id("wireless.address")
                        .label(tr("wireless.ip"))
                        .element_ref(&picker.input)
                        .auto_focus(true)
                        .flex_1()
                        .readonly(|| state().with(|s| s.busy))
                        .submit_behavior(SubmitBehavior::Submit)
                        .value(|| state().with(|s| s.address.clone()))
                        .on_change(move |value: &str| {
                            state().update(|s| {
                                s.address = value.to_owned();
                                s.error.clear();
                            });
                            picker.index.set(None);
                            picker.shown.set(true);
                        })
                        .on_key_press(move |key: &str| match key {
                            "ArrowUp" => picker.step(false),
                            "ArrowDown" => picker.step(true),
                            _ => {}
                        })
                        .on_submit(move |_: &str| picker.submit()),
                )
                .child(
                    view()
                        .tooltip(hint_tooltip(tr("wireless.help")))
                        .child(lucide_icon(Lucide::Info, 15., || {
                            color(theme().muted_foreground)
                        })),
                ),
        )
        .child(when(
            move || picker.shown.get(),
            move || {
                overlay()
                    .anchor(&anchor)
                    .placement(Placement::Bottom)
                    .align(Align::Start)
                    .offset(px(3.))
                    .margin(px(5.))
                    .on_press_outside(move |_: &Point<Points>| picker.dismiss())
                    .on_cancel(move || picker.dismiss())
                    .child(picker.suggestions(width))
            },
        ))
        .child(when(
            move || error.get().is_some(),
            move || {
                overlay()
                    .anchor(&anchor)
                    .placement(Placement::Bottom)
                    .align(Align::Start)
                    .offset(px(3.))
                    .margin(px(5.))
                    .child(
                        view()
                            .rounded(px(4.))
                            .px_2()
                            .py_1()
                            .border_1()
                            .border_color(|| theme().destructive)
                            .bg(|| theme().popover)
                            .shadow_sm()
                            .child(
                                text(move || error.get().map(|key| tr(key)()).unwrap_or_default())
                                    .text_size(px(12.))
                                    .text_color(|| theme().destructive),
                            ),
                    )
            },
        ))
}
