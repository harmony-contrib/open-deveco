//! Before-Launch target configuration chooser for "Run Another Configuration".
//! Selection lives in a transient picker state until confirmed so cancelling
//! never mutates the configuration draft.
use super::*;

pub(super) fn modal() -> View {
    let selection_valid = profiles::configuration_picker_selection_valid;
    let editing_missing = move || {
        profiles::configuration_picker().is_some_and(|picker| picker.editing.is_some())
            && !selection_valid()
    };
    crate::controls::modal_backdrop(
        tr("run_config.select_configuration"),
        crate::controls::modal_shell(460.)
            .test_id("configuration-picker")
            .text_color(|| theme().foreground)
            .child(crate::controls::tool_title(
                Lucide::Play,
                tr("run_config.select_configuration"),
            ))
            .child(when(editing_missing, || {
                text(tr("run_config.configuration_missing_hint"))
                    .test_id("configuration-picker-missing")
                    .w_full()
                    .whitespace_normal()
                    .text_size(px(12.))
                    .text_color(|| theme().destructive)
            }))
            .child(
                view()
                    .w_full()
                    .min_h(px(120.))
                    .max_h(px(320.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(|| theme().border)
                    .bg(|| theme().background)
                    .child(
                        scroll()
                            .w_full()
                            .child(view().w_full().flex_col().p_1().child(dynamic(move || {
                                let choices = profiles::configuration_target_choices();
                                if choices.is_empty() {
                                    return vec![
                                        view()
                                            .p_3()
                                            .child(
                                                text(tr("run_config.configuration_empty"))
                                                    .test_id("configuration-picker-empty")
                                                    .whitespace_normal()
                                                    .text_size(px(12.))
                                                    .text_color(|| theme().muted_foreground),
                                            )
                                            .into_element(),
                                    ];
                                }
                                choices
                                    .into_iter()
                                    .enumerate()
                                    .map(|(index, choice)| {
                                        let name = choice.name.clone();
                                        let select_name = name.clone();
                                        let selected_name = name.clone();
                                        let kind_label =
                                            nsh_core::t!(choice.kind.label_key()).to_string();
                                        let supported = choice.supported;
                                        let reason_kind = kind_label.clone();
                                        let reason = (!supported).then(|| {
                                            nsh_core::t!(
                                                "run_config.target_unsupported",
                                                kind = reason_kind
                                            )
                                            .to_string()
                                        });
                                        let active = move || {
                                            profiles::configuration_picker().is_some_and(|picker| {
                                                picker.selected == selected_name
                                            })
                                        };
                                        let background_name = name.clone();
                                        let mut row = button()
                                            .test_id(&format!("configuration-choice.{index}"))
                                            .selected(active)
                                            .disabled(move || !supported)
                                            .w_full()
                                            .min_h(px(32.))
                                            .px_2()
                                            .py_1()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .rounded(px(4.))
                                            .bg(move || {
                                                let selected = profiles::configuration_picker()
                                                    .is_some_and(|picker| {
                                                        picker.selected == background_name
                                                    });
                                                crate::controls::item_background(selected, false)
                                            })
                                            .hover(|s| s.bg(|| theme().accent))
                                            .on_press(move || {
                                                profiles::select_configuration_target(&select_name)
                                            })
                                            .child(
                                                text(name)
                                                    .flex_shrink_0()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_size(px(13.))
                                                    .text_color(|| theme().foreground),
                                            )
                                            .child(
                                                text(kind_label)
                                                    .flex_1()
                                                    .min_w(px(0.))
                                                    .truncate()
                                                    .text_size(px(11.))
                                                    .text_color(|| theme().muted_foreground),
                                            );
                                        if let Some(reason) = reason {
                                            row = row.child(
                                                text(reason)
                                                    .test_id(&format!(
                                                        "configuration-reason.{index}"
                                                    ))
                                                    .min_w(px(0.))
                                                    .whitespace_normal()
                                                    .text_size(px(11.))
                                                    .text_color(|| theme().destructive),
                                            );
                                        }
                                        row.into_element()
                                    })
                                    .collect()
                            }))),
                    ),
            )
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(
                        secondary_button(
                            tr("modals.cancel"),
                            profiles::cancel_configuration_picker,
                        )
                        .test_id("configuration-picker-cancel"),
                    )
                    .child(
                        primary_button(tr("modals.ok"), profiles::confirm_configuration_picker)
                            .test_id("configuration-picker-ok")
                            .disabled(move || !selection_valid()),
                    ),
            ),
    )
}
