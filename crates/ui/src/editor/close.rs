//! Only the last view of a modified file needs a decision from its user.
use crate::{
    controls::{modal_layer, modal_shell, popup_tabs, primary_button, secondary_button},
    i18n::tr,
    plugins::EditorTarget,
    store::ClosePlan,
};
use nsh_base::theme;
use nsh_core::prelude::*;

#[derive(Clone, Default)]
struct Pending {
    plan: Option<ClosePlan>,
    error: String,
}

fn pending() -> Signal<Pending> {
    crate::projects::local()
}

pub(crate) fn is_open() -> bool {
    pending().with(|s| s.plan.is_some())
}

pub(crate) fn present(plan: ClosePlan) {
    pending().set(Pending {
        plan: Some(plan),
        error: String::new(),
    });
}

fn cancel() {
    pending().set(Pending::default());
    crate::projects::after_render(|| EditorTarget::active().focus_source());
}

fn finish(save: bool) {
    let Some(plan) = pending().with_untracked(|s| s.plan.clone()) else {
        return;
    };
    match plan.complete(save) {
        Ok(()) => pending().set(Pending::default()),
        Err(_) if crate::store::disk_conflict_open() || crate::store::encoding_conflict_open() => {
            pending().set(Pending::default());
        }
        Err(message) => pending().update(|s| s.error = message),
    }
}

pub(crate) fn dialog() -> impl IntoElement {
    let files =
        pending().with_untracked(|s| s.plan.as_ref().map(ClosePlan::labels).unwrap_or_default());
    let save = element_ref();
    let discard = element_ref();
    let cancel_button = element_ref();
    popup_tabs(vec![save, discard, cancel_button]);
    crate::modals::dismiss_on_escape(cancel);
    crate::projects::after_render(move || save.focus());
    modal_layer(
        tr("editor.unsaved"),
        140,
        modal_shell(462.)
            .test_id("close-dirty")
            .child(text(tr("editor.save_changes")).font_weight(FontWeight::SEMIBOLD))
            .child(
                scroll().w_full().max_h(px(176.)).child(
                    view()
                        .flex_col()
                        .w_full()
                        .gap_1()
                        .children(files.into_iter().map(|path| {
                            text(path)
                                .text_size(px(13.))
                                .text_color(|| theme().muted_foreground)
                        })),
                ),
            )
            .child(when(
                || pending().with(|s| !s.error.is_empty()),
                || text(|| pending().with(|s| s.error.clone())).text_color(|| theme().destructive),
            ))
            .child(
                view()
                    .w_full()
                    .items_center()
                    .flex_row()
                    .gap_2()
                    .child(
                        secondary_button(tr("editor.discard_changes"), || finish(false))
                            .element_ref(&discard)
                            .test_id("close-discard"),
                    )
                    .child(view().flex_1())
                    .child(
                        secondary_button(tr("modals.cancel"), cancel)
                            .element_ref(&cancel_button)
                            .test_id("close-cancel"),
                    )
                    .child(
                        primary_button(tr("plugins.save_editor"), || finish(true))
                            .element_ref(&save)
                            .test_id("close-save"),
                    ),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store;
    use nsh_testing::Headless;

    #[component]
    fn Closing() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::update_active_content("draft".into());
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!(
                    "Tabs {:?} dirty {} content [{}]",
                    store::open_tabs(),
                    store::is_tab_dirty(0),
                    store::active_content()
                )
            }))
            .child(secondary_button("Close one", || store::close_tab(0)))
            .child(secondary_button("Close group", store::close_all_tabs))
            .child(secondary_button("Reopen", store::reopen_tab))
            .child(secondary_button("Close duplicate", || {
                store::split_tab(0, store::SplitDirection::Right);
                store::focus_group(true);
                store::close_tab(0);
            }))
            .child(secondary_button("Mark off", || {
                store::quick_preference(|p| {
                    p.editor_options.editor_tabs.mark_modified = false;
                })
            }))
            .child(text(|| {
                format!(
                    "mark {}",
                    store::editor_pref(|p| p.editor_options.editor_tabs.mark_modified) as u8
                )
            }))
            .child(when(is_open, dialog))
    }

    fn start() -> Headless {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Closing>());
        config.viewport = nsh_engine::Size::new(px(950.), px(620.));
        Headless::start(config).unwrap()
    }

    #[test]
    fn closing_the_last_view_can_cancel_or_save_and_keeps_the_other_tab() -> Result<(), String> {
        let mut ui = start();
        ui.wait_for("Tabs [0, 1] dirty true content [draft]")?;
        ui.press("Close duplicate")?;
        ui.wait_for_gone("id:close-dirty", std::time::Duration::from_secs(1))?;
        ui.press("Close one")?;
        ui.wait_for("id:close-save")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:close-dirty", std::time::Duration::from_secs(1))?;
        ui.wait_for("Tabs [0, 1] dirty true content [draft]")?;
        ui.press("Close one")?;
        ui.wait_for("id:close-save")?;
        ui.press("id:close-save")?;
        ui.wait_for("Tabs [1] dirty false content [abc]")?;
        ui.press("Reopen")?;
        ui.wait_for("Tabs [1, 0] dirty false content [draft]")
    }

    #[test]
    fn hidden_modified_marker_keeps_close_confirmation_for_the_last_view() -> Result<(), String> {
        let mut ui = start();
        ui.wait_for("mark 1")?;
        ui.press("Mark off")?;
        ui.wait_for("mark 0")?;
        ui.wait_for("Tabs [0, 1] dirty true content [draft]")?;
        ui.press("Close one")?;
        ui.wait_for("id:close-save")?;
        ui.wait_for("id:close-discard")?;
        ui.wait_for("id:close-cancel")?;
        ui.press("id:close-cancel")?;
        ui.wait_for_gone("id:close-dirty", std::time::Duration::from_secs(1))?;
        ui.wait_for("Tabs [0, 1] dirty true content [draft]")?;
        ui.press("Close one")?;
        ui.wait_for("id:close-save")?;
        ui.press("id:close-save")?;
        ui.wait_for("Tabs [1] dirty false content [abc]")
    }

    #[test]
    fn discarding_a_group_retires_dirty_buffers_and_reopens_from_disk() -> Result<(), String> {
        let mut ui = start();
        ui.wait_for("Close group")?;
        ui.press("Close group")?;
        ui.wait_for("id:close-cancel")?;
        ui.press("id:close-cancel")?;
        ui.wait_for("Tabs [0, 1] dirty true content [draft]")?;
        ui.press("Close group")?;
        ui.wait_for("id:close-discard")?;
        ui.press("id:close-discard")?;
        ui.wait_for("Tabs [] dirty false content []")?;
        ui.press("Reopen")?;
        ui.press("Reopen")?;
        // The fallback project service returns an empty document.
        ui.wait_for("Tabs [1, 0] dirty false content []")
    }
}
