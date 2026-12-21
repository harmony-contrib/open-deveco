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

pub(super) const THUMB: &str =
    "border-2 border-white shadow-sm focus-visible:outline-2 focus-visible:outline-ring";

fn slider(channel: ColorChannel, label: &'static str) -> impl IntoElement {
    // NSH draws the gradients inside the track, whose default height is zero.
    color_slider()
        .w(px(304.))
        .h(px(20.))
        .justify_center()
        .channel(channel)
        .accessibility_label(tr(label))
        .track_style(|s| {
            s.w_full()
                .h(px(12.))
                .rounded_full()
                .bg(|| theme().background)
        })
        .checkerboard_color(move || {
            (channel == ColorChannel::Alpha).then(|| color(theme().muted_foreground))
        })
        .thumb_class(THUMB)
        .thumb_style(|s| s.size(px(15.)).rounded_full())
        .fill_thumb(true)
}

fn channel(
    id: &'static str,
    label: &'static str,
    name: &'static str,
    channel: ColorChannel,
) -> impl IntoElement {
    channel_field(id, tr(label), name, ColorSpace::Rgb, channel)
}

pub(super) fn channel_field(
    id: &'static str,
    label: impl IntoReactive<SharedString>,
    name: &'static str,
    space: ColorSpace,
    channel: ColorChannel,
) -> impl IntoElement {
    view()
        .flex_col()
        .gap_1()
        .child(text(label).text_size(px(12.)))
        .child(
            color_field()
                .color_space(space)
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
    apply: impl Fn() + Clone + 'static,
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
    let submit = apply.clone();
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
                .child(
                    color_area()
                        .accessibility_label(tr("editor.color_area"))
                        .w(px(304.))
                        .h(px(146.))
                        .thumb_class(THUMB)
                        .thumb_style(|s| s.size(px(14.)).rounded_full())
                        .fill_thumb(true),
                )
                .child(slider(ColorChannel::Hue, "editor.color_hue"))
                .child(slider(ColorChannel::Alpha, "editor.color_alpha"))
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
                                        .on_submit(move |value: &str| {
                                            if let Some(color) = parse(value) {
                                                draft.set(color);
                                                submit();
                                            }
                                        }),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn Picker() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        let draft = signal(swatch("#3478E5").unwrap());
        let submitted = signal(String::new());
        view()
            .flex_col()
            .child(content(
                draft,
                || {},
                move || submitted.set(literal(draft.get_untracked(), true)),
            ))
            .child(text(move || format!("Submitted {}", submitted.get())))
    }

    #[test]
    fn enter_in_hex_submits_only_a_valid_argb_value() -> Result<(), String> {
        let cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Picker>());
        let mut app = nsh_testing::Headless::start(cfg).unwrap();
        app.wait_for("id:gutter-color")?;
        app.clear("id:gutter-color")?;
        app.type_text("id:gutter-color", "8011")?;
        app.submit("id:gutter-color")?;
        assert!(!app.screen().enabled("id:gutter-apply")?);
        app.type_text("id:gutter-color", "2233")?;
        app.submit("id:gutter-color")?;
        app.wait_for("Submitted #80112233")
    }
}
