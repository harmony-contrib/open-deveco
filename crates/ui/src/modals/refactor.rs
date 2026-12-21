//! A refactoring can only be applied after a successful, current preview.
use crate::controls::{modal_layer, modal_shell, primary_button, secondary_button, text_field};
use crate::i18n::{tr, tr_string};
use crate::store::refactor as model;
use nsh_base::theme;
use nsh_core::prelude::*;

pub fn refactor_dialog() -> impl IntoElement {
    super::dismiss_on_escape(model::close);
    let title = || {
        let title = model::title();
        if title.is_empty() {
            tr("refactor.open")()
        } else {
            title
        }
    };
    modal_layer(
        title,
        125,
        modal_shell(600.0)
            .child(
                text(title)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.))
                    .text_color(|| theme().popover_foreground),
            )
            .child(when(
                || model::title().is_empty(),
                || {
                    scroll().w_full().max_h(px(300.)).child(dynamic(|| {
                        let choices = model::options();
                        let mut actions = view().flex_col().gap_2().w_full();
                        if choices.iter().any(|item| item.3) {
                            actions = actions.child(
                                text(tr("refactor.select"))
                                    .text_size(px(12.))
                                    .text_color(|| theme().muted_foreground),
                            );
                        }
                        for (index, title, _, disabled) in choices {
                            actions = actions.child(
                                secondary_button(SharedString::from(title), move || {
                                    model::choose(index)
                                })
                                .disabled(disabled),
                            );
                        }
                        actions.into_element()
                    }))
                },
            ))
            .child(when(model::needs_parameter, || {
                text_field()
                    .w_full()
                    .h(px(32.))
                    .auto_focus(true)
                    .value(model::parameter)
                    .on_change(model::set_parameter)
                    .submit_behavior(SubmitBehavior::Submit)
                    .on_submit(|_: &str| {
                        if !model::pending() && !model::parameter().trim().is_empty() {
                            model::submit()
                        }
                    })
                    .placeholder(tr_string("refactor.parameter"))
            }))
            .child(when(model::pending, || {
                text(tr("refactor.pending"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground)
            }))
            .child(when(
                || model::details().is_some(),
                || {
                    scroll().w_full().max_h(px(260.)).child(
                        text(|| model::details().unwrap_or_default())
                            .text_size(px(12.))
                            .w_full()
                            .text_color(|| theme().popover_foreground),
                    )
                },
            ))
            .child(when(
                || model::error().is_some(),
                || {
                    text(|| model::error().unwrap_or_default())
                        .text_size(px(12.))
                        .text_color(|| theme().destructive)
                },
            ))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(secondary_button(tr("modals.cancel"), model::close))
                    .child(when(
                        || {
                            model::details().is_some()
                                || model::needs_parameter()
                                || (!model::title().is_empty() && model::error().is_some())
                        },
                        || {
                            primary_button(
                                || {
                                    if model::details().is_some() {
                                        tr("modals.plugin_rename_apply")()
                                    } else {
                                        tr("modals.plugin_rename_preview")()
                                    }
                                },
                                model::submit,
                            )
                            .disabled(|| {
                                model::pending()
                                    || (model::needs_parameter()
                                        && model::parameter().trim().is_empty())
                            })
                        },
                    )),
            ),
    )
}
