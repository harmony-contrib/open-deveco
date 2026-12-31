//! Before-Launch Hvigor task chooser. Selection stays in transient picker
//! state until confirmed so cancelling never mutates the configuration draft.
use super::*;

pub(super) fn modal() -> View {
    let selection_valid = profiles::hvigor_task_picker_selection_valid;
    crate::controls::modal_backdrop(
        tr("run_config.select_hvigor_task"),
        crate::controls::modal_shell(460.)
            .test_id("hvigor-task-picker")
            .text_color(|| theme().foreground)
            .child(crate::controls::tool_title(
                Lucide::Hammer,
                tr("run_config.select_hvigor_task"),
            ))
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
                                let tasks = profiles::hvigor_task_choices();
                                if tasks.is_empty() {
                                    return vec![
                                        view()
                                            .p_3()
                                            .child(
                                                text(tr("run_config.hvigor_task_empty"))
                                                    .test_id("hvigor-task-picker-empty")
                                                    .whitespace_normal()
                                                    .text_size(px(12.))
                                                    .text_color(|| theme().muted_foreground),
                                            )
                                            .into_element(),
                                    ];
                                }
                                tasks
                                    .into_iter()
                                    .map(|task| {
                                        let module =
                                            task.module.as_ref().map(|(name, _)| name.clone());
                                        let scope_label = module.clone().unwrap_or_else(|| {
                                            nsh_core::t!("run_config.hvigor_task_project")
                                                .to_string()
                                        });
                                        let name = task.name;
                                        let description = task.description;
                                        let label_name = name.clone();
                                        let choice_module = module.clone();
                                        let choice_name = name.clone();
                                        let active = move || {
                                            profiles::hvigor_task_picker().is_some_and(|picker| {
                                                picker.module == choice_module
                                                    && picker.name == choice_name
                                            })
                                        };
                                        let scope_id = module.as_deref().unwrap_or("@project");
                                        let test_id =
                                            format!("hvigor-task-choice:{scope_id}:{name}");
                                        let background_module = module.clone();
                                        let background_name = name.clone();
                                        button()
                                            .test_id(&test_id)
                                            .selected(active)
                                            .w_full()
                                            .h(px(32.))
                                            .px_2()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .rounded(px(4.))
                                            .bg(move || {
                                                let selected = profiles::hvigor_task_picker()
                                                    .is_some_and(|picker| {
                                                        picker.module == background_module
                                                            && picker.name == background_name
                                                    });
                                                crate::controls::item_background(selected, false)
                                            })
                                            .hover(|s| s.bg(|| theme().accent))
                                            .on_press(move || {
                                                profiles::select_hvigor_task(
                                                    module.as_deref(),
                                                    &name,
                                                )
                                            })
                                            .child(
                                                text(scope_label)
                                                    .flex_shrink_0()
                                                    .text_size(px(11.))
                                                    .text_color(|| theme().muted_foreground),
                                            )
                                            .child(
                                                text(label_name)
                                                    .flex_shrink_0()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_size(px(13.))
                                                    .text_color(|| theme().foreground),
                                            )
                                            .child(
                                                text(description)
                                                    .flex_1()
                                                    .min_w(px(0.))
                                                    .truncate()
                                                    .text_size(px(11.))
                                                    .text_color(|| theme().muted_foreground),
                                            )
                                            .into_element()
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
                        secondary_button(tr("modals.cancel"), profiles::cancel_hvigor_task_picker)
                            .test_id("hvigor-task-picker-cancel"),
                    )
                    .child(
                        primary_button(tr("modals.ok"), profiles::confirm_hvigor_task_picker)
                            .test_id("hvigor-task-picker-ok")
                            .disabled(move || !selection_valid()),
                    ),
            ),
    )
}
