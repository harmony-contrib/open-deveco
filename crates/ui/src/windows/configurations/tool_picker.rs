//! Before-Launch external tool chooser. Selection lives in a transient picker
//! state until confirmed so cancelling never mutates the configuration draft.
use super::*;
use open_deveco_core::model::developer_tools::ExternalTool;

fn find_tool<'a>(tools: &'a [ExternalTool], reference: &str) -> Option<&'a ExternalTool> {
    let reference = reference.trim();
    if reference.is_empty() {
        return None;
    }
    tools
        .iter()
        .find(|tool| tool.action().id == reference)
        .or_else(|| tools.iter().find(|tool| tool.action().title == reference))
}

pub(super) fn step_label(command: &str) -> String {
    let tools = store::external_tools();
    let reference = command.trim();
    if let Some(tool) = find_tool(&tools, reference) {
        format!(
            "{}: {}",
            nsh_core::t!("run_config.step_external"),
            tool.action().title
        )
    } else if reference.is_empty() {
        nsh_core::t!("run_config.step_external_missing")
    } else {
        let name = reference
            .strip_prefix(ExternalTool::PREFIX)
            .unwrap_or(reference);
        nsh_core::t!("run_config.step_external_deleted", tool = name)
    }
}

pub(super) fn modal() -> View {
    let selection_valid = profiles::external_tool_picker_selection_valid;
    let editing_deleted = move || {
        profiles::external_tool_picker().is_some_and(|picker| picker.editing.is_some())
            && !selection_valid()
    };
    crate::controls::modal_backdrop(
        tr("run_config.select_external_tool"),
        crate::controls::modal_shell(460.)
            .test_id("external-tool-picker")
            .text_color(|| theme().foreground)
            .child(crate::controls::tool_title(
                Lucide::Settings,
                tr("run_config.select_external_tool"),
            ))
            .child(when(editing_deleted, || {
                text(tr("run_config.external_tool_deleted_hint"))
                    .test_id("external-tool-picker-deleted")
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
                                let tools = store::external_tools();
                                if tools.is_empty() {
                                    return vec![
                                        view()
                                            .p_3()
                                            .child(
                                                text(tr("run_config.external_tool_empty"))
                                                    .test_id("external-tool-picker-empty")
                                                    .whitespace_normal()
                                                    .text_size(px(12.))
                                                    .text_color(|| theme().muted_foreground),
                                            )
                                            .into_element(),
                                    ];
                                }
                                tools
                                    .into_iter()
                                    .enumerate()
                                    .map(|(index, tool)| {
                                        let action = tool.action();
                                        let id = action.id;
                                        let selected_id = id.clone();
                                        let active = move || {
                                            profiles::external_tool_picker().is_some_and(|picker| {
                                                picker.selected == selected_id
                                            })
                                        };
                                        let background_id = id.clone();
                                        let group = tool.group;
                                        let show_group = !group.trim().is_empty();
                                        let description = tool.description;
                                        button()
                                            .test_id(&format!("external-tool-choice.{index}"))
                                            .selected(active)
                                            .w_full()
                                            .h(px(32.))
                                            .px_2()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .rounded(px(4.))
                                            .bg(move || {
                                                let selected = profiles::external_tool_picker()
                                                    .is_some_and(|picker| {
                                                        picker.selected == background_id
                                                    });
                                                crate::controls::item_background(selected, false)
                                            })
                                            .hover(|s| s.bg(|| theme().accent))
                                            .on_press(move || profiles::select_external_tool(&id))
                                            .child(when(
                                                move || show_group,
                                                move || {
                                                    text(group.clone())
                                                        .flex_shrink_0()
                                                        .text_size(px(11.))
                                                        .text_color(|| theme().muted_foreground)
                                                },
                                            ))
                                            .child(
                                                text(action.title)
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
                        secondary_button(
                            tr("modals.cancel"),
                            profiles::cancel_external_tool_picker,
                        )
                        .test_id("external-tool-picker-cancel"),
                    )
                    .child(
                        primary_button(tr("modals.ok"), profiles::confirm_external_tool_picker)
                            .test_id("external-tool-picker-ok")
                            .disabled(move || !selection_valid()),
                    ),
            ),
    )
}
