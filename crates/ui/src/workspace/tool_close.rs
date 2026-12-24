//! Confirmation for closing tool window tabs that own a running process or draft.
use crate::{
    controls::{modal_shell, popup_tabs, primary_button, secondary_button},
    i18n::{tr, tr_string},
    store::dock::{self, CloseAction, PendingCloseView, TabRisk},
};
use nsh_base::theme;
use nsh_core::prelude::*;

fn risk_message(risk: TabRisk, label: &str) -> Option<String> {
    Some(match risk {
        TabRisk::Build => tr_string("window.close_confirm_build")(),
        TabRisk::Terminal => nsh_core::t!("window.close_confirm_terminal", name = label),
        TabRisk::Session => nsh_core::t!("window.close_confirm_session", name = label),
        TabRisk::Draft => nsh_core::t!("window.close_confirm_draft", name = label),
    })
}

fn action_title(action: CloseAction) -> String {
    tr_string(match action {
        CloseAction::Active => "window.close_active_tab",
        CloseAction::Others => "window.close_other_tabs",
        CloseAction::All => "window.close_all_tabs",
    })()
}

fn confirm_label(pending: &PendingCloseView) -> String {
    let mut draft = false;
    let mut stop = false;
    for risk in pending.tabs.iter().filter_map(|tab| tab.risk) {
        match risk {
            TabRisk::Draft => draft = true,
            TabRisk::Terminal | TabRisk::Session => stop = true,
            TabRisk::Build => {}
        }
    }
    if draft {
        tr_string("window.close_discard")()
    } else if stop {
        tr_string("run_tabs.stop_close")()
    } else {
        tr_string("window.close_action")()
    }
}

pub(crate) fn dialog() -> AnyElement {
    let Some(pending) = dock::pending_close() else {
        return view().hidden().into_element();
    };
    crate::modals::dismiss_on_escape(|| crate::projects::on_project(dock::cancel_pending_close));
    let cancel = element_ref();
    let confirm = element_ref();
    popup_tabs(vec![cancel, confirm]);
    nsh_core::element::after_render(move || cancel.focus());
    let confirm_text = confirm_label(&pending);
    let tool_name = tr_string(pending.tool.key())();
    let tabs = pending.tabs.clone();
    crate::controls::modal_surface(130)
        .child(
            modal_shell(460.)
                .test_id("tool-tabs-close-confirm")
                .child(
                    text(tr("window.close_tabs_title"))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(14.))
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(SharedString::from(format!(
                        "{} · {} · {}",
                        tool_name,
                        action_title(pending.action),
                        tr("window.close_tabs_message")()
                    )))
                    .text_size(px(12.5))
                    .text_color(|| theme().muted_foreground),
                )
                .child(
                    scroll().w_full().max_h(px(168.)).child(
                        view()
                            .w_full()
                            .flex_col()
                            .gap_1p5()
                            .children(tabs.into_iter().map(|tab| {
                                let message =
                                    tab.risk.and_then(|risk| risk_message(risk, &tab.label));
                                view()
                                    .w_full()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        text(SharedString::from(tab.label))
                                            .text_size(px(13.))
                                            .text_color(|| theme().foreground),
                                    )
                                    .when_some(message, |row, message| {
                                        row.child(
                                            text(SharedString::from(message))
                                                .test_id("tool-tabs-close-warning")
                                                .text_size(px(12.))
                                                .text_color(|| theme().destructive),
                                        )
                                    })
                            })),
                    ),
                )
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(
                            secondary_button(tr("modals.cancel"), || {
                                crate::projects::on_project(dock::cancel_pending_close)
                            })
                            .element_ref(&cancel)
                            .test_id("tool-tabs-close-cancel"),
                        )
                        .child(
                            primary_button(SharedString::from(confirm_text), || {
                                crate::projects::on_project(dock::accept_pending_close)
                            })
                            .element_ref(&confirm)
                            .test_id("tool-tabs-close-confirm-action"),
                        ),
                ),
        )
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        controls::button,
        store::{BottomTab, dock::Mode, dock::Tool},
    };
    use nsh_core::platform::{Idiom, Os};
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use std::time::Duration;

    #[cfg(feature = "terminal")]
    #[component]
    fn TerminalCloseHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::terminal::reset();
        crate::store::terminal::new_session();
        crate::store::terminal::new_session();
        Tool::Bottom(BottomTab::Terminal).set_mode(Mode::Dock);
        crate::workbench::apply_keymap(Default::default());
        crate::app_menu::install();
        let input = element_ref();
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || {
                    format!(
                        "tabs={} active={:?} pending={} editor={:?}",
                        crate::store::terminal::tabs().len(),
                        crate::store::terminal::active(),
                        dock::close_confirm_open(),
                        crate::store::open_tabs(),
                    )
                })
                .test_id("tool-close-state"),
            )
            .child(
                button()
                    .test_id("tool-close-all")
                    .on_press(dock::close_all_tabs)
                    .child(text("Close All")),
            )
            .child(crate::workspace::workspace_shell())
            .child(
                crate::controls::text_field_with_ref(input)
                    .test_id("tool-close-input")
                    .auto_focus(true),
            )
            .child(
                button()
                    .test_id("tool-focus-input")
                    .on_press(move || input.focus())
                    .child(text("Focus input")),
            )
    }

    #[cfg(feature = "terminal")]
    #[test]
    fn keyboard_close_active_confirms_cancels_with_focus_return_and_closes_terminal_tab()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<TerminalCloseHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = Idiom::Desktop;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("terminal close harness");
        app.wait_for("tabs=2 active=Some(2) pending=false editor=[0, 1]")?;
        app.press("id:tool-focus-input")?;
        app.type_text("id:tool-close-input", "a")?;

        app.press_key("ctrl+shift+f4")?;
        app.wait_for("id:tool-tabs-close-confirm")?;
        app.wait_for("tabs=2 active=Some(2) pending=true editor=[0, 1]")?;
        app.wait_for("text:/Closing terminal session/")?;
        // Escape cancels the modal and returns focus to the input that owned the caret.
        app.press_key("escape")?;
        app.wait_for_gone("id:tool-tabs-close-confirm", Duration::from_secs(1))?;
        app.wait_for("tabs=2 active=Some(2) pending=false editor=[0, 1]")?;
        app.press_key("b")?;
        assert_eq!(app.screen().input_text("id:tool-close-input")?, Some("ab"));

        app.press_key("ctrl+shift+f4")?;
        app.wait_for("id:tool-tabs-close-confirm-action")?;
        app.press_key("tab")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:tool-tabs-close-confirm", Duration::from_secs(1))?;
        app.wait_for("tabs=1 active=Some(1) pending=false editor=[0, 1]")?;
        Ok(())
    }

    #[cfg(feature = "terminal")]
    #[test]
    fn close_all_tabs_keeps_tabs_until_confirmed_and_never_closes_editor_files()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<TerminalCloseHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = Idiom::Desktop;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("terminal close harness");
        app.wait_for("tabs=2 active=Some(2) pending=false editor=[0, 1]")?;
        app.press("id:tool-close-all")?;
        app.wait_for("tabs=2 active=Some(2) pending=true editor=[0, 1]")?;
        app.press("id:tool-tabs-close-cancel")?;
        app.wait_for_gone("id:tool-tabs-close-confirm", Duration::from_secs(1))?;
        app.wait_for("tabs=2 active=Some(2) pending=false editor=[0, 1]")?;

        app.press("id:tool-close-all")?;
        app.wait_for("id:tool-tabs-close-confirm-action")?;
        app.press("id:tool-tabs-close-confirm-action")?;
        app.wait_for_gone("id:tool-tabs-close-confirm", Duration::from_secs(1))?;
        app.wait_for("tabs=0 active=None pending=false editor=[0, 1]")?;
        Ok(())
    }

    #[component]
    fn RunningBuildCloseHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::build_output::test_start_running_sync();
        Tool::Bottom(BottomTab::BuildOutput).set_mode(Mode::Dock);
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || {
                    format!(
                        "sync={} pending={} risk={:?} editor={:?}",
                        crate::store::build_output::opened(crate::store::build_output::Page::Sync),
                        dock::close_confirm_open(),
                        dock::pending_close()
                            .and_then(|pending| pending.tabs.first().and_then(|tab| tab.risk)),
                        crate::store::open_tabs(),
                    )
                })
                .test_id("build-close-state"),
            )
            .child(
                button()
                    .test_id("build-close-active")
                    .on_press(dock::close_active_tab)
                    .child(text("Close Active")),
            )
            .child(crate::workspace::workspace_shell())
    }

    #[test]
    fn running_build_output_close_requires_confirmation_and_keeps_tabs_when_cancelled()
    -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<RunningBuildCloseHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = Idiom::Desktop;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("running build close harness");
        app.wait_for("sync=true pending=false risk=None editor=[0, 1]")?;
        app.press("id:build-close-active")?;
        app.wait_for("id:tool-tabs-close-confirm")?;
        app.wait_for("sync=true pending=true risk=Some(Build) editor=[0, 1]")?;
        app.wait_for("text:/build keeps running/")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:tool-tabs-close-confirm", Duration::from_secs(1))?;
        app.wait_for("sync=true pending=false risk=None editor=[0, 1]")?;

        app.press("id:build-close-active")?;
        app.wait_for("id:tool-tabs-close-confirm-action")?;
        app.press("id:tool-tabs-close-confirm-action")?;
        app.wait_for_gone("id:tool-tabs-close-confirm", Duration::from_secs(1))?;
        app.wait_for("sync=false pending=false risk=None editor=[0, 1]")?;
        Ok(())
    }
}
