//! The two breakpoint expression fields share one transient multiline editor.
use crate::{
    controls::{icon_button, text_field},
    i18n::{tr, tr_string},
    icons::Lucide,
};
use nsh_base::theme;
use nsh_core::prelude::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Expression {
    anchor: ElementRef,
    value: Signal<String>,
    label: &'static str,
}

type Expanded = Signal<Option<Expression>>;

pub(super) fn field(
    value: Signal<String>,
    expanded: Expanded,
    condition: bool,
    label: &'static str,
    submit: impl Fn() + 'static,
) -> impl IntoElement {
    let (id, action) = if condition {
        ("bp-popover-condition", "debugger.expand_condition")
    } else {
        ("bp-popover-log", "debugger.expand_log")
    };
    let anchor = element_ref();
    let expand = move || {
        expanded.set(Some(Expression {
            anchor,
            value,
            label,
        }))
    };
    let focused = signal(false);
    effect(move || {
        if focused.get() && expanded.get().is_none() {
            nsh_core::element::on_key_with(
                "shift+enter",
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    over_focused: nsh_core::keymap::OverFocused::Always,
                    ..Default::default()
                },
                move |_| expand(),
            );
        }
    });
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(
            text(tr(label))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    text_field()
                        .element_ref(&anchor)
                        .test_id(id)
                        .label(tr(label))
                        .placeholder(tr_string(label))
                        .auto_focus(condition)
                        .flex_1()
                        .min_w(px(0.))
                        .value(move || value.get())
                        .on_focus(move || focused.set(true))
                        .on_blur(move || focused.set(false))
                        .on_change(move |v: &str| value.set(v.to_owned()))
                        .on_submit(move |_: &str| submit()),
                )
                .child(
                    icon_button(Lucide::Maximize, tr(action), || false, expand)
                        .test_id(&format!("{id}-expand")),
                ),
        )
}

pub(super) fn collapse(expanded: Expanded) {
    if let Some(field) = expanded.get_untracked() {
        expanded.set(None);
        nsh_core::element::after_render(move || field.anchor.focus());
    }
}

pub(super) fn editor(expanded: Expanded) -> impl IntoElement {
    dynamic(move || {
        let Some(Expression {
            anchor,
            value,
            label,
        }) = expanded.get()
        else {
            return view().into_element();
        };
        let close = move || collapse(expanded);
        overlay()
            .anchor(&anchor)
            .placement(Placement::Bottom)
            .align(Align::Start)
            .margin(px(8.))
            .offset(px(2.))
            .on_press_outside(move |_: &Point<Points>| close())
            .child(
                view()
                    .w(px(390.))
                    .max_w(relative(1.))
                    .flex_col()
                    .p_2()
                    .gap_1()
                    .rounded_md()
                    .border_1()
                    .border_color(|| theme().border)
                    .shadow_md()
                    .bg(|| theme().popover)
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(text(tr(label)).text_size(px(12.)))
                            .child(
                                icon_button(
                                    Lucide::Minimize,
                                    tr("debugger.collapse_editor"),
                                    || false,
                                    close,
                                )
                                .test_id("bp-popover-collapse"),
                            ),
                    )
                    .child(
                        text_field()
                            .w_full()
                            .h(px(120.))
                            .test_id("bp-popover-multiline")
                            .label(tr(label))
                            .multiline(true)
                            .submit_behavior(SubmitBehavior::Newline)
                            .auto_focus(true)
                            .value(move || value.get())
                            .on_change(move |v: &str| value.set(v.to_owned())),
                    ),
            )
            .into_element()
    })
}
