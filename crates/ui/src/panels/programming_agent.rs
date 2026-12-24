//! Left-sidebar Programming Agent tool view. It is independent from the
//! right-side chat Assistant, runs code tasks through the configured AI
//! provider only after an explicit first-use agreement, shows the actual
//! provider and authorization boundary, and never impersonates Huawei's
//! proprietary DevEco Code or CodeGenie services.
use crate::{
    controls::{inline_input, primary_button, scope_chip, secondary_button},
    i18n::{tr, tr_string},
    store::{self, LeftToolTab, programming_agent::Status},
};
use nsh_base::theme;
use nsh_core::{LineHeight, prelude::*};

fn panel_focus() -> (ElementRef, Signal<bool>) {
    let panel = element_ref();
    let focused = signal(false);
    panel.on_focus_in(move || focused.set(true));
    panel.on_focus_out(move || focused.set(false));
    (panel, focused)
}

fn open_assistant() {
    store::ai::open(store::ai::Page::Chat);
}

fn configure_service() {
    store::ai::open(store::ai::Page::Model);
}

fn accept() {
    store::programming_agent::accept_agreement();
}

fn review() {
    store::programming_agent::review_agreement();
}

/// Closing the left tool window or declining returns focus to the editor.
fn close() {
    if LeftToolTab::ProgrammingAgent.visible() {
        store::select_left_stripe_tab(LeftToolTab::ProgrammingAgent);
    }
    if let Some((_, editor)) = crate::editor::editing::target().api() {
        editor.focus();
    }
}

/// Declining never edits AI Assistant settings or the data-analysis choice.
fn decline() {
    store::programming_agent::decline_agreement();
    close();
}

fn dismiss() {
    if store::programming_agent::status() == Status::Agreement {
        decline();
    } else {
        close();
    }
}

fn latest_turn() -> Option<(usize, String, bool)> {
    store::ai::chat().with(|chat| {
        let index = chat.turns.len().checked_sub(1)?;
        let turn = chat.turns.get(index)?;
        Some((index, turn.reply.clone(), turn.complete))
    })
}

fn provider_line() -> impl IntoElement {
    text(move || {
        let provider = store::programming_agent::provider_summary();
        nsh_core::t!("programming_agent.provider", provider = provider)
    })
    .test_id("programming-agent-provider")
    .w_full()
    .text_size(px(11.5))
    .line_height(LineHeight::Normal)
    .text_color(|| theme().muted_foreground)
}

fn data_analysis_toggle() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(
            scope_chip(
                tr("programming_agent.data_analysis"),
                store::programming_agent::data_analysis_enabled,
                store::programming_agent::toggle_data_analysis,
            )
            .test_id("programming-agent-data-analysis"),
        )
        .child(
            text(tr("programming_agent.data_analysis_notice"))
                .test_id("programming-agent-data-analysis-notice")
                .w_full()
                .text_size(px(11.))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().muted_foreground),
        )
}

fn state_notice(test_id: &'static str, title_key: &'static str, detail_key: &'static str) -> View {
    view()
        .test_id(test_id)
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_1()
        .p_2()
        .rounded(move || theme().radius)
        .bg(|| theme().muted)
        .border_1()
        .border_color(|| theme().border)
        .child(
            text(tr(title_key))
                .w_full()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(
            text(tr(detail_key))
                .w_full()
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().muted_foreground),
        )
}

fn configure_actions() -> View {
    view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            secondary_button(tr("programming_agent.configure"), configure_service)
                .test_id("programming-agent-configure"),
        )
        .child(
            secondary_button(tr("programming_agent.open_assistant"), open_assistant)
                .test_id("programming-agent-open-assistant"),
        )
}

fn agreement_layout() -> View {
    let focus = element_ref();
    crate::projects::after_render(move || focus.focus());
    let mut terms = view()
        .test_id("programming-agent-agreement-terms")
        .w_full()
        .flex_col()
        .gap_2();
    for key in [
        "programming_agent.agreement_scope",
        "programming_agent.agreement_authorization",
        "programming_agent.agreement_data",
        "programming_agent.agreement_tools",
        "programming_agent.agreement_privacy",
        "programming_agent.agreement_availability",
        "programming_agent.agreement_responsibility",
        "programming_agent.agreement_decline",
        "programming_agent.agreement_consent",
    ] {
        terms = terms.child(
            text(tr(key))
                .w_full()
                .text_size(px(12.))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().foreground),
        );
    }
    view()
        .test_id("programming-agent-agreement")
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .gap_2()
        .p_3()
        .child(
            text(tr("programming_agent.agreement_title"))
                .w_full()
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(
            text(tr("programming_agent.agreement_intro"))
                .w_full()
                .text_size(px(12.))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().muted_foreground),
        )
        .child(provider_line())
        .child(
            scroll()
                .test_id("programming-agent-agreement-scroll")
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .rounded(px(6.))
                .border_1()
                .border_color(|| theme().border)
                .bg(|| theme().card)
                .child(view().w_full().p_3().child(terms)),
        )
        .child(data_analysis_toggle())
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap_2()
                .child(
                    secondary_button(tr("programming_agent.decline"), decline)
                        .element_ref(&focus)
                        .test_id("programming-agent-decline"),
                )
                .child(
                    primary_button(tr("programming_agent.accept"), accept)
                        .test_id("programming-agent-accept"),
                ),
        )
}

fn declined_view() -> View {
    let focus = element_ref();
    crate::projects::after_render(move || focus.focus());
    view()
        .test_id("programming-agent-declined")
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .gap_2()
        .p_3()
        .child(
            text(tr("programming_agent.agreement_title"))
                .w_full()
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(
            text(tr("programming_agent.agreement_declined"))
                .w_full()
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().muted_foreground),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    primary_button(tr("programming_agent.review_agreement"), review)
                        .element_ref(&focus)
                        .test_id("programming-agent-review"),
                ),
        )
}

fn supported_body(
    draft: Signal<String>,
    busy: Memo<bool>,
    latest: Memo<Option<(usize, String, bool)>>,
) -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_2()
        .p_3()
        .child(state_notice(
            "programming-agent-state-supported",
            "programming_agent.state_supported",
            "programming_agent.supported_detail",
        ))
        .child(provider_line())
        .child(
            text(tr("programming_agent.authorization"))
                .test_id("programming-agent-authorization")
                .w_full()
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().muted_foreground),
        )
        .child(data_analysis_toggle())
        .child(
            text(tr("programming_agent.notice"))
                .w_full()
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().muted_foreground),
        )
        .child(
            view()
                .w_full()
                .flex_col()
                .gap_1()
                .child(
                    text(tr("programming_agent.prompt"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    inline_input()
                        .test_id("programming-agent-prompt")
                        .w_full()
                        .h(px(74.))
                        .multiline(true)
                        .placeholder(tr_string("programming_agent.prompt_placeholder"))
                        .value(move || draft.get())
                        .on_change(move |value: &str| draft.set(value.to_owned())),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            primary_button(tr("programming_agent.run"), move || {
                                if store::ai::run_programming_agent(&draft.get_untracked()) {
                                    draft.set(String::new());
                                }
                            })
                            .test_id("programming-agent-run")
                            .disabled(move || busy.get() || draft.with(|v| v.trim().is_empty())),
                        )
                        .child(when(
                            move || busy.get(),
                            || {
                                secondary_button(tr("programming_agent.stop"), store::ai::stop)
                                    .test_id("programming-agent-stop")
                            },
                        ))
                        .child(
                            secondary_button(
                                tr("programming_agent.open_assistant"),
                                open_assistant,
                            )
                            .test_id("programming-agent-open-assistant"),
                        ),
                )
                .child(when(
                    || store::ai::chat().with(|c| !c.error.is_empty()),
                    || {
                        text(|| store::ai::chat().with(|c| SharedString::from(c.error.clone())))
                            .test_id("programming-agent-error")
                            .w_full()
                            .text_size(px(12.))
                            .text_color(|| theme().destructive)
                    },
                ))
                .child(when(
                    move || busy.get(),
                    || {
                        text(tr("programming_agent.running"))
                            .test_id("programming-agent-running")
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground)
                    },
                )),
        )
        .child(
            view()
                .w_full()
                .flex_col()
                .gap_1()
                .child(
                    text(tr("programming_agent.latest"))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                )
                .child(dynamic(move || match latest.get() {
                    Some((index, reply, complete)) => view()
                        .w_full()
                        .flex_col()
                        .gap_1()
                        .child(super::assistant::agent_calls(index))
                        .child(
                            scroll().w_full().max_h(px(180.)).child(
                                text(SharedString::from(if reply.is_empty() && !complete {
                                    nsh_core::t!("programming_agent.running")
                                } else {
                                    reply
                                }))
                                .test_id("programming-agent-reply")
                                .w_full()
                                .text_size(px(12.))
                                .text_color(|| theme().foreground),
                            ),
                        )
                        .child(super::assistant::agent_consent())
                        .into_element(),
                    None => text(tr("programming_agent.no_turns"))
                        .test_id("programming-agent-no-turns")
                        .w_full()
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                        .into_element(),
                })),
        )
        .child(
            text(tr("programming_agent.limits"))
                .w_full()
                .text_size(px(11.))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().muted_foreground),
        )
}

fn body() -> View {
    let draft = signal(String::new());
    let busy = computed(store::ai::busy);
    let latest = computed(latest_turn);
    let status = computed(store::programming_agent::status);
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .child(dynamic(move || match status.get() {
            Status::Agreement => agreement_layout().into_element(),
            Status::Declined => declined_view().into_element(),
            Status::NotConfigured => scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(
                    view()
                        .w_full()
                        .flex_col()
                        .gap_2()
                        .p_3()
                        .child(state_notice(
                            "programming-agent-state-not-configured",
                            "programming_agent.state_not_configured",
                            "programming_agent.not_configured",
                        ))
                        .child(provider_line())
                        .child(configure_actions()),
                )
                .into_element(),
            Status::ServiceUnavailable => scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(
                    view()
                        .w_full()
                        .flex_col()
                        .gap_2()
                        .p_3()
                        .child(state_notice(
                            "programming-agent-state-unavailable",
                            "programming_agent.state_unavailable",
                            "programming_agent.unavailable",
                        ))
                        .child(provider_line())
                        .child(configure_actions()),
                )
                .into_element(),
            Status::Supported => scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(supported_body(draft, busy, latest))
                .into_element(),
        }))
}

pub(crate) fn left_panel() -> View {
    let (root, focused) = panel_focus();
    effect(move || {
        if focused.get() && !crate::modals::is_open() {
            crate::modals::dismiss_on_escape(dismiss);
        }
    });
    view()
        .test_id("programming-agent-panel")
        .element_ref(&root)
        .w_full()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .child(body())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreError, CoreResult,
        ai::{AiProvider, AiRequest, AiService, AiSettings, McpTool},
    };
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    struct CountingProvider {
        calls: Arc<AtomicUsize>,
    }

    impl AiProvider for CountingProvider {
        fn stream(&self, _: &AiRequest, _: &AtomicBool, _: &mut dyn FnMut(&str)) -> CoreResult<()> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Err(CoreError::NotImplemented("programming agent test"))
        }

        fn tools(&self, _: &AtomicBool) -> CoreResult<Vec<McpTool>> {
            Ok(Vec::new())
        }

        fn call_tool(&self, _: &str, _: &str, _: &AtomicBool) -> CoreResult<String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Err(CoreError::NotImplemented("programming agent test"))
        }
    }

    struct MockService {
        settings: Mutex<AiSettings>,
        provider_available: bool,
        calls: Arc<AtomicUsize>,
    }

    impl AiService for MockService {
        fn provider(&self) -> CoreResult<Arc<dyn AiProvider>> {
            if self.provider_available {
                Ok(Arc::new(CountingProvider {
                    calls: self.calls.clone(),
                }))
            } else {
                Err(CoreError::NotImplemented("service unavailable"))
            }
        }

        fn settings(&self) -> AiSettings {
            self.settings.lock().unwrap().clone()
        }

        fn configure(&self, settings: AiSettings, _: String) -> CoreResult<()> {
            *self.settings.lock().unwrap() = settings;
            Ok(())
        }
    }

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    fn mock_service(settings: AiSettings, provider_available: bool) -> (Arc<MockService>, Restore) {
        let old = crate::services::default_services();
        let restore = Restore(old.clone());
        let service = Arc::new(MockService {
            settings: Mutex::new(settings),
            provider_available,
            calls: Arc::new(AtomicUsize::new(0)),
        });
        crate::services::set_app_services(AppServices {
            ai: Some(service.clone()),
            ..old
        });
        (service, restore)
    }

    fn configured() -> AiSettings {
        AiSettings {
            enabled: true,
            endpoint: "http://127.0.0.1:9/v1".into(),
            model: "mock".into(),
            ..Default::default()
        }
    }

    #[component]
    fn PanelHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        view().size_full().flex_col().child(left_panel())
    }

    #[component]
    fn AcceptedHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::quick_preference(|prefs| prefs.programming_agent.agreement_accepted = true);
        view().size_full().flex_col().child(left_panel())
    }

    #[test]
    fn first_use_agreement_shows_provider_and_off_by_default_data_analysis_and_sends_nothing()
    -> Result<(), String> {
        let settings = configured();
        let (service, _restore) = mock_service(settings.clone(), true);
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<PanelHarness>());
        cfg.viewport = Size::new(px(360.), px(520.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:programming-agent-panel")?;
        app.wait_for("id:programming-agent-agreement")?;
        app.wait_for("id:programming-agent-agreement-scroll")?;
        app.wait_for("id:programming-agent-accept")?;
        app.wait_for("id:programming-agent-decline")?;
        app.wait_for("First-use agreement and privacy notice")?;
        app.wait_for("Provider: OpenAI · mock")?;
        app.wait_for("id:programming-agent-data-analysis")?;
        assert!(
            !app.screen()
                .selected("id:programming-agent-data-analysis")?
        );
        assert_eq!(app.screen().count("id:programming-agent-run")?, 0);
        assert_eq!(app.screen().count("id:programming-agent-prompt")?, 0);
        app.scroll("id:programming-agent-agreement-scroll", px(200.))?;
        app.press("id:programming-agent-data-analysis")?;
        assert!(
            app.screen()
                .selected("id:programming-agent-data-analysis")?
        );
        assert_eq!(service.settings(), settings);
        assert_eq!(service.calls.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[test]
    fn decline_and_review_preserve_assistant_settings_and_data_analysis() -> Result<(), String> {
        let settings = configured();
        let (service, _restore) = mock_service(settings.clone(), true);
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<PanelHarness>());
        cfg.viewport = Size::new(px(360.), px(560.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:programming-agent-agreement")?;
        app.press("id:programming-agent-data-analysis")?;
        app.press("id:programming-agent-decline")?;
        app.wait_for("id:programming-agent-declined")?;
        app.wait_for_gone(
            "id:programming-agent-agreement",
            std::time::Duration::from_secs(1),
        )?;
        assert_eq!(service.settings(), settings);
        assert_eq!(service.calls.load(Ordering::SeqCst), 0);
        app.press("id:programming-agent-review")?;
        app.wait_for("id:programming-agent-agreement")?;
        assert!(
            app.screen()
                .selected("id:programming-agent-data-analysis")?
        );
        app.press_key("escape")?;
        app.wait_for("id:programming-agent-declined")?;
        assert_eq!(service.settings(), settings);
        assert_eq!(service.calls.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[test]
    fn accepted_agreement_distinguishes_supported_not_configured_and_unavailable()
    -> Result<(), String> {
        let (service, _restore) = mock_service(configured(), true);
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<AcceptedHarness>());
        cfg.viewport = Size::new(px(360.), px(900.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:programming-agent-state-supported")?;
        app.wait_for("id:programming-agent-prompt")?;
        app.wait_for("id:programming-agent-authorization")?;
        app.wait_for("id:programming-agent-run")?;
        app.wait_for("Provider: OpenAI · mock")?;
        app.wait_for("id:programming-agent-no-turns")?;
        app.wait_for("id:programming-agent-data-analysis")?;
        assert!(
            !app.screen()
                .selected("id:programming-agent-data-analysis")?
        );
        assert_eq!(service.calls.load(Ordering::SeqCst), 0);
        drop(app);
        drop(_restore);

        let (service, _restore) = mock_service(
            AiSettings {
                enabled: false,
                ..configured()
            },
            true,
        );
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<AcceptedHarness>());
        cfg.viewport = Size::new(px(360.), px(520.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:programming-agent-state-not-configured")?;
        app.wait_for("id:programming-agent-configure")?;
        app.wait_for("Not configured")?;
        assert_eq!(app.screen().count("id:programming-agent-run")?, 0);
        assert_eq!(service.calls.load(Ordering::SeqCst), 0);
        drop(app);
        drop(_restore);

        let (service, _restore) = mock_service(configured(), false);
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<AcceptedHarness>());
        cfg.viewport = Size::new(px(360.), px(520.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:programming-agent-state-unavailable")?;
        app.wait_for("Service unavailable")?;
        assert_eq!(
            app.screen().count("id:programming-agent-state-supported")?,
            0
        );
        assert_eq!(service.calls.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[component]
    fn GateHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        view()
            .size_full()
            .flex_col()
            .child(
                secondary_button("Run without accepting", || {
                    store::ai::run_programming_agent("Sensitive project content");
                })
                .test_id("programming-agent-direct-run"),
            )
            .child(text(|| {
                format!(
                    "turns:{} error:{}",
                    store::ai::chat().with(|chat| chat.turns.len()),
                    store::ai::chat().with(|chat| chat.error.clone())
                )
            }))
    }

    #[test]
    fn run_programming_agent_refuses_project_content_before_agreement_acceptance()
    -> Result<(), String> {
        let (service, _restore) = mock_service(configured(), true);
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<GateHarness>());
        cfg.viewport = Size::new(px(420.), px(220.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:programming-agent-direct-run")?;
        app.press("id:programming-agent-direct-run")?;
        app.wait_for("text:/Accept the Programming Agent first-use agreement/")?;
        app.wait_for("text:/turns:0/")?;
        assert_eq!(service.calls.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[test]
    fn accepted_agreement_without_a_host_service_reports_unavailable() -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<AcceptedHarness>());
        cfg.viewport = Size::new(px(360.), px(520.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:programming-agent-state-unavailable")?;
        app.wait_for("text:/The Programming Agent service is unavailable/")?;
        Ok(())
    }
}
