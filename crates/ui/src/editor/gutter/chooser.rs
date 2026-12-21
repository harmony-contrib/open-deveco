//! DevEco edits hex as AARRGGBB. NSH's native hex field uses RRGGBBAA.
use nsh_base::{
    ColorChannel, ColorPickerEvent, ColorSpace, color_area, color_field, color_picker,
    color_slider, theme,
};
use nsh_core::prelude::*;

use super::{literal, swatch};
use crate::{
    controls::{popup_key, primary_button, secondary_button, text_field},
    i18n::tr,
};

fn channel(
    id: &'static str,
    label: &'static str,
    name: &'static str,
    channel: ColorChannel,
) -> impl IntoElement {
    view()
        .flex_col()
        .gap_1()
        .child(text(tr(label)).text_size(px(12.)))
        .child(
            color_field()
                .color_space(ColorSpace::Rgb)
                .channel(channel)
                .test_id(id)
                .accessibility_label(tr(name))
                .w(px(43.))
                .h(px(26.))
                .px_1()
                .text_size(px(12.))
                .border_1()
                .rounded(|| theme().radius)
                .border_color(|| theme().input)
                .focus(|s| s.border_color(|| theme().ring))
                .bg(|| theme().background),
        )
}

pub(super) fn content(
    draft: Signal<Hsla>,
    cancel: impl Fn() + Copy + 'static,
    apply: impl Fn() + 'static,
) -> impl IntoElement {
    // Keep an incomplete input while typing. Reformat after blur or when
    // another control changes the color, preserving all eight hex digits.
    let hex = signal(None::<String>);
    let value = move || {
        hex.get()
            .unwrap_or_else(|| literal(draft.get(), true)[1..].to_owned())
    };
    let invalid =
        computed(move || hex.with(|value| value.as_ref().is_some_and(|s| parse(s).is_none())));
    let normalize = move || {
        if !invalid.get() {
            hex.set(None);
        }
    };
    let commit = move || {
        if !invalid.get() {
            apply();
        }
    };
    popup_key("escape", cancel);
    view()
        .p_3()
        .flex_col()
        .gap_2()
        .child(
            text(tr("editor.choose_color"))
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            color_picker()
                .value(move || Some(draft.get()))
                .on_change(move |event: &ColorPickerEvent| {
                    if let ColorPickerEvent::Change(next, _) = event {
                        draft.set(*next);
                        hex.set(None);
                    }
                })
                .child(color_area().w(px(304.)).h(px(146.)))
                .child(
                    color_slider()
                        .w(px(304.))
                        .h(px(20.))
                        .channel(ColorChannel::Hue),
                )
                .child(
                    color_slider()
                        .w(px(304.))
                        .h(px(20.))
                        .channel(ColorChannel::Alpha),
                )
                .child(
                    view()
                        .flex_row()
                        .gap_2()
                        .child(channel(
                            "gutter-red",
                            "editor.color_red_short",
                            "editor.color_red",
                            ColorChannel::Red,
                        ))
                        .child(channel(
                            "gutter-green",
                            "editor.color_green_short",
                            "editor.color_green",
                            ColorChannel::Green,
                        ))
                        .child(channel(
                            "gutter-blue",
                            "editor.color_blue_short",
                            "editor.color_blue",
                            ColorChannel::Blue,
                        ))
                        .child(channel(
                            "gutter-alpha",
                            "editor.color_alpha_short",
                            "editor.color_alpha",
                            ColorChannel::Alpha,
                        ))
                        .child(
                            view()
                                .flex_col()
                                .gap_1()
                                .child(text(tr("editor.color_hex_short")).text_size(px(12.)))
                                .child(
                                    text_field()
                                        .test_id("gutter-color")
                                        .label(tr("editor.color_hex"))
                                        .w(px(100.))
                                        .h(px(26.))
                                        .value(value)
                                        .style_when(
                                            move || invalid.get(),
                                            |s| s.border_color(|| theme().destructive),
                                        )
                                        .on_change(move |s: &str| {
                                            hex.set(Some(s.to_owned()));
                                            if let Some(color) = parse(s) {
                                                draft.set(color);
                                            }
                                        })
                                        .on_blur(normalize)
                                        .on_submit(move |_: &str| normalize()),
                                ),
                        ),
                ),
        )
        .child(
            view()
                .flex_row()
                .justify_end()
                .gap_1()
                .child(secondary_button(tr("modals.cancel"), cancel))
                .child(
                    primary_button(tr("modals.ok"), commit)
                        .test_id("gutter-apply")
                        .disabled(move || invalid.get()),
                ),
        )
}

fn parse(hex: &str) -> Option<Hsla> {
    let hex = hex.trim();
    swatch(&format!("#{}", hex.strip_prefix('#').unwrap_or(hex)))
}
