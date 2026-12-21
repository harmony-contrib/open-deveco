//! The pattern editor's opaque RGB chooser. The source gutter has a separate
//! ARGB literal format and keeps its alpha channel.
use super::chooser::{THUMB, channel_field};
use crate::{
    controls::{primary_button, secondary_button, text_field},
    i18n::tr,
};
use nsh_base::{ColorChannel, ColorPickerEvent, ColorSpace, color_picker, color_slider, theme};
use nsh_core::{element::ImageSrc, geometry::Axis, prelude::*};
use std::f32::consts::TAU;

const DIAMETER: f32 = 202.;

fn rgb(hex: &str) -> Option<Hsla> {
    let digits = hex.trim();
    let digits = digits.strip_prefix('#').unwrap_or(digits);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Hsla::parse_hex(digits).ok()
}

fn hsb(x: f32, y: f32, value: f32) -> Hsla {
    let h = (-y).atan2(x).rem_euclid(TAU) / TAU;
    let l = value * (1. - x.hypot(y).min(1.) * 0.5);
    let span = l.min(1. - l);
    let s = if span > 0. {
        ((value - l) / span).clamp(0., 1.)
    } else {
        0.
    };
    Hsla { h, s, l, a: 1. }
}

fn polar(c: Hsla) -> (f32, f32, f32) {
    let v = c.l + c.s * c.l.min(1. - c.l);
    let s = if v > 0. { 2. * (1. - c.l / v) } else { 0. };
    let (sin, cos) = (c.h * TAU).sin_cos();
    (s * cos, -s * sin, v)
}

// Render once at 2x. Brightness scales the whole disk, so changing it only
// updates the black overlay. Pointer and marker use the same polar transform.
fn wheel_bitmap() -> ImageSrc {
    const EDGE: u32 = 404;
    let mut pixels = Vec::with_capacity((EDGE * EDGE * 4) as usize);
    let radius = EDGE as f32 * 0.5;
    for y in 0..EDGE {
        for x in 0..EDGE {
            let dx = (x as f32 + 0.5) / radius - 1.;
            let dy = (y as f32 + 0.5) / radius - 1.;
            let mut c = hsb(dx, dy, 1.);
            c.a = ((1. - dx.hypot(dy)) * radius + 0.5).clamp(0., 1.);
            pixels.extend(nsh_core::Color::from(c).0.to_be_bytes());
        }
    }
    ImageSrc::rgba(EDGE, EDGE, pixels)
}

fn wheel(draft: Signal<Hsla>, hex: Signal<Option<String>>) -> impl IntoElement {
    let origin = stored((0f32, 0f32));
    let place = move |x: f32, y: f32| {
        let (_, _, v) = polar(draft.get_untracked());
        let x = x * 2. / DIAMETER - 1.;
        let y = y * 2. / DIAMETER - 1.;
        draft.set(hsb(x, y, if v == 0. { 1. } else { v }));
        hex.set(None);
    };
    view()
        .size(px(DIAMETER))
        .flex_shrink_0()
        .test_id("opaque-wheel")
        .claim_touches(TouchClaim::on_start().ask(|req: &ClaimRequest| req.claim()))
        .keep_touches(true)
        .on_responder_grant(move |e: &ResponderEvent| {
            let point = (e.location.x.0, e.location.y.0);
            origin.replace(point);
            place(point.0, point.1);
        })
        .on_responder_move(move |e: &ResponderEvent| {
            let (x, y) = origin.get();
            let delta = e.gesture.delta;
            place(x + delta.x.0, y + delta.y.0);
        })
        .child(
            image(wheel_bitmap())
                .size_full()
                .pointer_events(PointerEvents::None),
        )
        .child(
            view()
                .absolute()
                .inset_0()
                .rounded_full()
                .bg(move || {
                    color(Hsla {
                        h: 0.,
                        s: 0.,
                        l: 0.,
                        a: 1. - polar(draft.get()).2,
                    })
                })
                .pointer_events(PointerEvents::None),
        )
        .child(
            view()
                .absolute()
                .size(px(12.))
                .rounded_full()
                .border_2()
                .border_color(|| {
                    color(Hsla {
                        h: 0.,
                        s: 0.,
                        l: 1.,
                        a: 1.,
                    })
                })
                .shadow_sm()
                .pointer_events(PointerEvents::None)
                .style_with(move |s| {
                    let (x, y, _) = polar(draft.get());
                    s.left(px((x + 1.) * DIAMETER / 2. - 6.))
                        .top(px((y + 1.) * DIAMETER / 2. - 6.))
                }),
        )
}

pub(crate) fn opaque_picker(
    draft: Signal<Hsla>,
    cancel: impl Fn() + Copy + 'static,
    apply: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let original = draft.get_untracked();
    let revert = move || {
        draft.set(original);
        cancel()
    };
    crate::modals::dismiss_on_escape(revert);
    let hex = signal(None::<String>);
    let invalid = computed(move || hex.with(|s| s.as_ref().is_some_and(|v| rgb(v).is_none())));
    let commit = move || {
        if invalid.get_untracked() {
            return;
        }
        draft.update(|c| c.a = 1.);
        apply();
    };
    let input = element_ref();
    nsh_core::element::after_render(move || {
        input.focus();
        input.set_selection(0, 6);
    });
    let opaque = move || Hsla {
        a: 1.,
        ..draft.get()
    };
    let fields = view()
        .flex_col()
        .flex_1()
        .gap_3()
        .child(
            view()
                .w_full()
                .h(px(32.))
                .flex_row()
                .rounded(px(4.))
                .overflow_hidden()
                .child(
                    view()
                        .flex_1()
                        .bg(move || color(Hsla { a: 1., ..original })),
                )
                .child(view().flex_1().bg(move || color(opaque()))),
        )
        .child(
            view()
                .flex_row()
                .gap_3()
                .child(channel_field(
                    "opaque-red",
                    tr("editor.color_red_short"),
                    "editor.color_red",
                    ColorSpace::Rgb,
                    ColorChannel::Red,
                ))
                .child(channel_field(
                    "opaque-green",
                    tr("editor.color_green_short"),
                    "editor.color_green",
                    ColorSpace::Rgb,
                    ColorChannel::Green,
                ))
                .child(channel_field(
                    "opaque-blue",
                    tr("editor.color_blue_short"),
                    "editor.color_blue",
                    ColorSpace::Rgb,
                    ColorChannel::Blue,
                )),
        )
        .child(
            view()
                .flex_row()
                .gap_3()
                .child(channel_field(
                    "opaque-hue",
                    "H",
                    "editor.color_hue",
                    ColorSpace::Hsb,
                    ColorChannel::Hue,
                ))
                .child(channel_field(
                    "opaque-saturation",
                    "S",
                    "customization.color_saturation",
                    ColorSpace::Hsb,
                    ColorChannel::Saturation,
                ))
                .child(channel_field(
                    "opaque-value",
                    "B",
                    "customization.color_brightness",
                    ColorSpace::Hsb,
                    ColorChannel::Brightness,
                )),
        )
        .child(
            view()
                .flex_row()
                .gap_2()
                .items_center()
                .child(text("#").text_size(px(13.)))
                .child(
                    text_field()
                        .element_ref(&input)
                        .test_id("opaque-hex")
                        .auto_focus(true)
                        .w(px(132.))
                        .h(px(28.))
                        .label(tr("editor.color_hex_short"))
                        .value(move || {
                            hex.get()
                                .unwrap_or_else(|| opaque().to_hex()[1..].to_owned())
                        })
                        .style_when(
                            move || invalid.get(),
                            |s| s.border_color(|| theme().destructive),
                        )
                        .on_change(move |s: &str| {
                            hex.set(Some(s.to_owned()));
                            if let Some(c) = rgb(s) {
                                draft.set(c);
                            }
                        })
                        .on_blur(move || {
                            if !invalid.get() {
                                hex.set(None)
                            }
                        })
                        .on_submit(move |s: &str| {
                            if let Some(c) = rgb(s) {
                                draft.set(c);
                                apply();
                            }
                        }),
                ),
        );
    view()
        .w_full()
        .flex_1()
        .flex_col()
        .p_4()
        .gap_4()
        .child(
            color_picker()
                .value(move || Some(opaque()))
                .on_change(move |e: &ColorPickerEvent| {
                    if let ColorPickerEvent::Change(next, _) = e {
                        draft.set(Hsla { a: 1., ..*next });
                        hex.set(None);
                    }
                })
                .child(
                    view()
                        .flex_row()
                        .w_full()
                        .gap_4()
                        .items_center()
                        .child(wheel(draft, hex))
                        .child(
                            color_slider()
                                .axis(Axis::Vertical)
                                .channel(ColorChannel::Brightness)
                                .color_space(ColorSpace::Hsb)
                                .accessibility_label(tr("customization.color_brightness"))
                                .w(px(20.))
                                .h(px(DIAMETER))
                                .items_center()
                                .track_style(|s| s.h_full().w(px(13.)).rounded_full())
                                .thumb_class(THUMB)
                                .thumb_style(|s| s.size(px(15.)).rounded_full())
                                .fill_thumb(true),
                        )
                        .child(fields),
                ),
        )
        .child(
            view()
                .flex_row()
                .w_full()
                .justify_end()
                .gap_2()
                .child(secondary_button(tr("modals.cancel"), revert))
                .child(
                    primary_button(tr("customization.color_choose"), commit)
                        .test_id("opaque-choose")
                        .disabled(move || invalid.get()),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_and_six_digit_hex_round_trip_without_alpha() {
        for sample in ["3478E5", "000000", "FFFFFF", "AA22EE", "008800", "#ABCDEF"] {
            let color = rgb(sample).unwrap();
            let (x, y, v) = polar(color);
            assert_eq!(hsb(x, y, v).to_hex(), color.to_hex());
            assert_eq!(color.a, 1.);
        }
        for invalid in ["#FF3478E5", "abc", "12345G", "##3478E5"] {
            assert!(rgb(invalid).is_none());
        }
    }
}
