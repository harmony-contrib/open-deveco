//! Voluntary product-experience survey. Both the right stripe and Help route
//! through one configured HTTPS address, and the browser opens only after the
//! user confirms.
use super::*;
use crate::{
    controls::{primary_button, secondary_button},
    i18n::{tr, tr_string},
    icons::Lucide,
    modals::dialogs::{dialog_footer, dialog_surface},
    windows::tool_window,
};
use nsh_core::{desktop::WindowKind, prelude::*};

#[derive(Clone, PartialEq, Eq, Debug, Default)]
enum Step {
    #[default]
    Closed,
    Confirm(String),
    Unavailable,
}

fn state() -> Signal<Step> {
    projects::local()
}

pub(crate) fn url() -> Option<String> {
    store::editor_pref(|p| p.maintenance.survey_url().map(str::to_owned))
}

pub(crate) fn available() -> bool {
    url().is_some()
}

pub(crate) fn open() {
    let next = match url() {
        Some(url) => Step::Confirm(url),
        None => Step::Unavailable,
    };
    state().set(next);
}

fn close() {
    state().set(Step::Closed);
}

fn confirm() {
    let Step::Confirm(url) = state().get_untracked() else {
        return;
    };
    state().set(Step::Closed);
    drop(nsh_core::element::open_url(url));
}

fn content() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    dialog_surface(Lucide::MessageCircleQuestionMark, "maintenance.survey").child(dynamic(|| {
        let step = state().get();
        let (message, url) = match &step {
            Step::Closed => return view(),
            Step::Confirm(url) => (nsh_core::t!("maintenance.survey_notice"), Some(url.clone())),
            Step::Unavailable => (nsh_core::t!("maintenance.survey_unavailable"), None),
        };
        let focus = element_ref();
        nsh_core::element::after_render(move || focus.focus());
        let label = if matches!(step, Step::Confirm(_)) {
            "modals.cancel"
        } else {
            "modals.close"
        };
        let mut footer = dialog_footer().child(
            secondary_button(tr(label), close)
                .element_ref(&focus)
                .min_w(px(80.)),
        );
        if matches!(step, Step::Confirm(_)) {
            footer = footer.child(
                primary_button(tr("maintenance.survey_open"), confirm)
                    .test_id("survey.confirm")
                    .min_w(px(110.)),
            );
        }
        let mut body = view().w_full().p_5().flex_col().gap_3().child(
            text(message)
                .test_id("survey.message")
                .w_full()
                .text_size(px(13.)),
        );
        if let Some(url) = url {
            body = body.child(
                text(url)
                    .test_id("survey.url")
                    .w_full()
                    .text_size(px(12.))
                    .text_color(crate::theme::link),
            );
        }
        view()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .flex_col()
            .child(scroll().w_full().min_h(px(0.)).flex_1().child(body))
            .child(footer)
    }))
}

pub(crate) fn window() -> impl IntoElement {
    tool_window(
        "ide-satisfaction-survey",
        WindowKind::Dialog,
        (520., 236.),
        tr_string("maintenance.survey"),
        || !matches!(state().with(|step| step.clone()), Step::Closed),
        |open| {
            if !open {
                close();
            }
        },
        content,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use std::time::Duration;

    const SURVEY: &str = "https://survey.example.test/ide?channel=desktop";

    #[component]
    fn ConfiguredHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::store::quick_preference(|p| {
            p.maintenance.satisfaction_survey_url = Some(SURVEY.into());
        });
        view()
            .size_full()
            .child(secondary_button("Open survey", open).test_id("survey.open"))
            .child(window())
    }

    #[component]
    fn UnconfiguredHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        view()
            .size_full()
            .child(secondary_button("Open survey", open).test_id("survey.open"))
            .child(window())
    }

    #[test]
    fn survey_requires_confirmation_and_cancel_paths_return_without_opening() -> Result<(), String>
    {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ConfiguredHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("id:survey.open")?;
        for action in ["escape", "enter", "native", "Cancel"] {
            ui.press("id:survey.open")?;
            ui.wait_for("id:survey.confirm")?;
            ui.wait_for("text:/voluntary/")?;
            ui.wait_for("text:/survey.example.test/")?;
            assert!(ui.screen().opened_urls().is_empty());
            match action {
                "escape" => ui.press_key(action)?,
                "enter" => ui.press_key(action)?,
                "native" => ui.press_window_close("ide-satisfaction-survey-8")?,
                _ => ui.press(action)?,
            }
            ui.wait_for_gone("id:survey.confirm", Duration::from_secs(1))?;
            assert!(ui.screen().opened_urls().is_empty());
        }
        ui.press("id:survey.open")?;
        ui.wait_for("id:survey.confirm")?;
        ui.press_key("tab")?;
        ui.press_key("enter")?;
        ui.wait_for_gone("id:survey.confirm", Duration::from_secs(1))?;
        assert_eq!(ui.screen().opened_urls(), [SURVEY]);
        Ok(())
    }

    #[test]
    fn unconfigured_survey_explains_availability_without_opening_a_url() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<UnconfiguredHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("id:survey.open")?;
        ui.press("id:survey.open")?;
        ui.wait_for("text:/No satisfaction survey is configured/")?;
        assert_eq!(ui.screen().count("id:survey.confirm")?, 0);
        assert_eq!(ui.screen().count("id:survey.url")?, 0);
        ui.press_key("escape")?;
        ui.wait_for_gone("id:survey.message", Duration::from_secs(1))?;
        assert!(ui.screen().opened_urls().is_empty());
        Ok(())
    }
}
