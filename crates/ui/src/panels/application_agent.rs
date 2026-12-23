//! Right-side Application Agent tool window. Project-level agent tasks run
//! through the configured AI provider and local workspace tools after an
//! explicit first-use agreement; no proprietary cloud agent service is
//! impersonated and no connection state is fabricated.
use crate::{
    controls::{inline_input, primary_button, secondary_button},
    i18n::{tr, tr_string},
    services::app_services,
    store::{self, RightPanelTab, application_agent::Status},
};
use nsh_base::theme;
use nsh_core::{LineHeight, prelude::*};
use regex::Regex;
use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Intent {
    name: String,
    file: PathBuf,
    line: u32,
}

static INTENT_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""?intentName"?\s*:\s*"([^"]+)""#).expect("intent regex"));

fn parse_intents(text: &str, path: &Path) -> Vec<Intent> {
    let Some(start) = text
        .find("\"insightIntents\"")
        .or_else(|| text.find("insightIntents"))
    else {
        return Vec::new();
    };
    let tail = &text[start..];
    INTENT_NAME
        .captures_iter(tail)
        .filter_map(|caps| {
            let value = caps.get(1)?;
            let line = text[..start + value.start()].lines().count() as u32;
            Some(Intent {
                name: value.as_str().to_owned(),
                file: path.to_path_buf(),
                line,
            })
        })
        .collect()
}

fn insight_intents() -> Vec<Intent> {
    if !store::application_agent::agreement_accepted() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for module in store::project_modules() {
        for relative in ["src/main/module.json5", "src/main/module.json"] {
            let path = module.root.join(relative);
            let Ok(text) = app_services().project.read_project_file(&path) else {
                continue;
            };
            if text.trim().is_empty() {
                continue;
            }
            found.extend(parse_intents(&text, &path));
            break;
        }
    }
    found
}

fn debug_intent(intent: &Intent) {
    let prompt = format!(
        "{} — {} ({})",
        nsh_core::t!("application_agent.intent_prompt"),
        intent.name,
        intent.file.display()
    );
    store::ai::run_agent(&prompt);
}

fn latest_turn() -> Option<(usize, String, bool)> {
    store::ai::chat().with(|chat| {
        let index = chat.turns.len().checked_sub(1)?;
        let turn = chat.turns.get(index)?;
        Some((index, turn.reply.clone(), turn.complete))
    })
}

fn accept() {
    store::application_agent::accept_agreement();
}

fn review() {
    store::application_agent::review_agreement();
}

/// Declining never edits AI Assistant settings. When the tool is docked we
/// also close it so the user returns to the workspace.
fn decline() {
    store::application_agent::decline_agreement();
    if store::dock::Tool::Right(RightPanelTab::ApplicationAgent).visible() {
        store::select_right_stripe_tab(RightPanelTab::ApplicationAgent);
    }
}

fn dismiss_agreement() {
    if store::application_agent::status() == Status::Agreement {
        decline();
    }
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
            secondary_button(tr("application_agent.configure"), || {
                store::select_settings_page(store::SettingsPage::Assistant)
            })
            .test_id("application-agent-configure"),
        )
        .child(
            secondary_button(tr("application_agent.open_assistant"), || {
                store::select_right_stripe_tab(RightPanelTab::Assistant)
            })
            .test_id("application-agent-open-assistant"),
        )
}

fn agreement_layout() -> View {
    let focus = element_ref();
    crate::projects::after_render(move || focus.focus());
    let mut terms = view()
        .test_id("application-agent-agreement-terms")
        .w_full()
        .flex_col()
        .gap_2();
    for key in [
        "application_agent.agreement_scope",
        "application_agent.agreement_authorization",
        "application_agent.agreement_data",
        "application_agent.agreement_tools",
        "application_agent.agreement_privacy",
        "application_agent.agreement_availability",
        "application_agent.agreement_responsibility",
        "application_agent.agreement_decline",
        "application_agent.agreement_consent",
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
        .test_id("application-agent-agreement")
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .gap_2()
        .p_3()
        .child(
            text(tr("application_agent.agreement_title"))
                .w_full()
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(
            text(tr("application_agent.agreement_intro"))
                .w_full()
                .text_size(px(12.))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().muted_foreground),
        )
        .child(
            scroll()
                .test_id("application-agent-agreement-scroll")
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .rounded(px(6.))
                .border_1()
                .border_color(|| theme().border)
                .bg(|| theme().card)
                .child(view().w_full().p_3().child(terms)),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap_2()
                .child(
                    secondary_button(tr("application_agent.decline"), decline)
                        .element_ref(&focus)
                        .test_id("application-agent-decline"),
                )
                .child(
                    primary_button(tr("application_agent.accept"), accept)
                        .test_id("application-agent-accept"),
                ),
        )
}

fn declined_view() -> View {
    let focus = element_ref();
    crate::projects::after_render(move || focus.focus());
    view()
        .test_id("application-agent-declined")
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .gap_2()
        .p_3()
        .child(
            text(tr("application_agent.agreement_title"))
                .w_full()
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(
            text(tr("application_agent.agreement_declined"))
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
                    primary_button(tr("application_agent.review_agreement"), review)
                        .element_ref(&focus)
                        .test_id("application-agent-review"),
                ),
        )
}

fn supported_body(
    draft: Signal<String>,
    busy: Memo<bool>,
    latest: Memo<Option<(usize, String, bool)>>,
    intents: Memo<Vec<Intent>>,
) -> View {
    let mut col = view().w_full().min_w(px(0.)).flex_col().gap_2().p_3();
    col = col
        .child(state_notice(
            "application-agent-state-supported",
            "application_agent.state_supported",
            "application_agent.supported_detail",
        ))
        .child(
            text(tr("application_agent.notice"))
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
                    text(tr("application_agent.prompt"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    inline_input()
                        .test_id("application-agent-prompt")
                        .w_full()
                        .h(px(74.))
                        .multiline(true)
                        .placeholder(tr_string("application_agent.prompt_placeholder"))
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
                            primary_button(tr("application_agent.run"), move || {
                                if store::ai::run_agent(&draft.get_untracked()) {
                                    draft.set(String::new());
                                }
                            })
                            .test_id("application-agent-run")
                            .disabled(move || busy.get() || draft.with(|v| v.trim().is_empty())),
                        )
                        .child(when(
                            move || busy.get(),
                            || {
                                secondary_button(tr("application_agent.stop"), store::ai::stop)
                                    .test_id("application-agent-stop")
                            },
                        ))
                        .child(
                            secondary_button(tr("application_agent.open_assistant"), || {
                                store::select_right_stripe_tab(RightPanelTab::Assistant)
                            })
                            .test_id("application-agent-open-assistant"),
                        ),
                )
                .child(when(
                    || store::ai::chat().with(|c| !c.error.is_empty()),
                    || {
                        text(|| store::ai::chat().with(|c| SharedString::from(c.error.clone())))
                            .test_id("application-agent-error")
                            .w_full()
                            .text_size(px(12.))
                            .text_color(|| theme().destructive)
                    },
                ))
                .child(when(
                    move || busy.get(),
                    || {
                        text(tr("application_agent.running"))
                            .test_id("application-agent-running")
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
                    text(tr("application_agent.latest"))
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
                                    nsh_core::t!("application_agent.running")
                                } else {
                                    reply
                                }))
                                .test_id("application-agent-reply")
                                .w_full()
                                .text_size(px(12.))
                                .text_color(|| theme().foreground),
                            ),
                        )
                        .child(super::assistant::agent_consent())
                        .into_element(),
                    None => text(tr("application_agent.no_turns"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                        .into_element(),
                })),
        )
        .child(
            view()
                .w_full()
                .flex_col()
                .gap_1()
                .child(
                    text(tr("application_agent.intents"))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                )
                .child(dynamic(move || {
                    let items = intents.get();
                    if items.is_empty() {
                        return text(tr("application_agent.intents_empty"))
                            .test_id("application-agent-intents-empty")
                            .w_full()
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground)
                            .into_element();
                    }
                    let mut list = view().w_full().flex_col().gap_1();
                    for (index, intent) in items.into_iter().enumerate() {
                        let relative = intent
                            .file
                            .strip_prefix(store::current_project_root())
                            .unwrap_or(&intent.file)
                            .display()
                            .to_string();
                        let target = intent.clone();
                        let path = intent.file.clone();
                        let line = intent.line;
                        list = list.child(
                            view()
                                .w_full()
                                .flex_col()
                                .gap_1()
                                .rounded(px(5.))
                                .border_1()
                                .border_color(|| theme().border)
                                .p_2()
                                .child(
                                    view()
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            text(SharedString::from(intent.name))
                                                .text_size(px(12.))
                                                .text_color(|| theme().foreground),
                                        )
                                        .child(
                                            text(SharedString::from(relative))
                                                .text_size(px(11.))
                                                .text_color(|| theme().muted_foreground),
                                        ),
                                )
                                .child(
                                    view()
                                        .flex_row()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            secondary_button(
                                                tr("application_agent.debug_intent"),
                                                move || debug_intent(&target),
                                            )
                                            .test_id(&format!("application-agent-debug-{index}")),
                                        )
                                        .child(
                                            secondary_button(
                                                tr("application_agent.open_manifest"),
                                                move || {
                                                    store::open_diagnostic_location(
                                                        path.clone(),
                                                        line.max(1),
                                                        1,
                                                    )
                                                },
                                            )
                                            .test_id(
                                                &format!("application-agent-manifest-{index}"),
                                            ),
                                        ),
                                ),
                        );
                    }
                    list.into_element()
                })),
        )
        .child(
            text(tr("application_agent.limits"))
                .w_full()
                .text_size(px(11.))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().muted_foreground),
        );
    col
}

fn body() -> View {
    let draft = signal(String::new());
    let busy = computed(store::ai::busy);
    let latest = computed(latest_turn);
    let status = computed(store::application_agent::status);
    let intents = computed(move || {
        if status.get() == Status::Supported {
            insight_intents()
        } else {
            Vec::new()
        }
    });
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
                            "application-agent-state-not-configured",
                            "application_agent.state_not_configured",
                            "application_agent.not_configured",
                        ))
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
                            "application-agent-state-unavailable",
                            "application_agent.state_unavailable",
                            "application_agent.unavailable",
                        ))
                        .child(configure_actions()),
                )
                .into_element(),
            Status::Supported => scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(supported_body(draft, busy, latest, intents))
                .into_element(),
        }))
}

pub(crate) fn panel() -> impl IntoElement {
    crate::modals::dismiss_on_escape(dismiss_agreement);
    view()
        .test_id("application-agent-panel")
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().background)
        .child(
            super::tool_header()
                .border_b_1()
                .border_color(|| theme().border)
                .child(crate::controls::tool_title(
                    || crate::icons::Lucide::Bot,
                    || tr("application_agent.title")(),
                ))
                .child(view().flex_1())
                .child(super::hide_tool()),
        )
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
            Err(CoreError::NotImplemented("application agent test"))
        }

        fn tools(&self, _: &AtomicBool) -> CoreResult<Vec<McpTool>> {
            Ok(Vec::new())
        }

        fn call_tool(&self, _: &str, _: &str, _: &AtomicBool) -> CoreResult<String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Err(CoreError::NotImplemented("application agent test"))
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

    #[component]
    fn PanelHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        view()
            .size_full()
            .flex_col()
            .child(panel())
            .child(crate::controls::floating_context_menu_layer())
    }

    #[component]
    fn AcceptedHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::quick_preference(|prefs| prefs.application_agent.agreement_accepted = true);
        view()
            .size_full()
            .flex_col()
            .child(panel())
            .child(crate::controls::floating_context_menu_layer())
    }

    #[test]
    fn first_use_agreement_is_scrollable_and_sends_nothing() -> Result<(), String> {
        let (service, _restore) = mock_service(
            AiSettings {
                enabled: true,
                endpoint: "http://127.0.0.1:9/v1".into(),
                model: "mock".into(),
                ..Default::default()
            },
            true,
        );
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<PanelHarness>());
        cfg.viewport = Size::new(px(460.), px(420.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:application-agent-panel")?;
        app.wait_for("id:application-agent-agreement")?;
        app.wait_for("id:application-agent-agreement-scroll")?;
        app.wait_for("id:application-agent-accept")?;
        app.wait_for("id:application-agent-decline")?;
        app.wait_for("First-use cooperation agreement")?;
        app.wait_for("text:/Authorization terms/")?;
        assert_eq!(app.screen().count("id:application-agent-run")?, 0);
        assert_eq!(app.screen().count("id:application-agent-prompt")?, 0);
        assert_eq!(app.screen().count("id:application-agent-intents-empty")?, 0);
        app.scroll("id:application-agent-agreement-scroll", px(200.))?;
        assert_eq!(service.calls.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[test]
    fn decline_and_review_preserve_assistant_settings_and_send_nothing() -> Result<(), String> {
        let settings = AiSettings {
            enabled: true,
            endpoint: "http://127.0.0.1:9/v1".into(),
            model: "mock".into(),
            ..Default::default()
        };
        let (service, _restore) = mock_service(settings.clone(), true);
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<PanelHarness>());
        cfg.viewport = Size::new(px(460.), px(520.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:application-agent-agreement")?;
        app.press("id:application-agent-decline")?;
        app.wait_for("id:application-agent-declined")?;
        app.wait_for_gone(
            "id:application-agent-agreement",
            std::time::Duration::from_secs(1),
        )?;
        assert_eq!(service.settings(), settings);
        assert_eq!(service.calls.load(Ordering::SeqCst), 0);
        app.press("id:application-agent-review")?;
        app.wait_for("id:application-agent-agreement")?;
        app.press_key("escape")?;
        app.wait_for("id:application-agent-declined")?;
        assert_eq!(service.settings(), settings);
        assert_eq!(service.calls.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[test]
    fn accepted_agreement_distinguishes_supported_not_configured_and_unavailable()
    -> Result<(), String> {
        let (service, _restore) = mock_service(
            AiSettings {
                enabled: true,
                endpoint: "http://127.0.0.1:9/v1".into(),
                model: "mock".into(),
                ..Default::default()
            },
            true,
        );
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<AcceptedHarness>());
        cfg.viewport = Size::new(px(460.), px(760.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:application-agent-state-supported")?;
        app.wait_for("id:application-agent-prompt")?;
        app.wait_for("id:application-agent-intents-empty")?;
        app.wait_for("Supported")?;
        assert_eq!(service.calls.load(Ordering::SeqCst), 0);
        drop(app);
        drop(_restore);

        let (service, _restore) = mock_service(
            AiSettings {
                enabled: false,
                endpoint: "http://127.0.0.1:9/v1".into(),
                model: "mock".into(),
                ..Default::default()
            },
            true,
        );
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<AcceptedHarness>());
        cfg.viewport = Size::new(px(460.), px(520.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:application-agent-state-not-configured")?;
        app.wait_for("id:application-agent-configure")?;
        app.wait_for("Not configured")?;
        assert_eq!(app.screen().count("id:application-agent-run")?, 0);
        assert_eq!(service.calls.load(Ordering::SeqCst), 0);
        drop(app);
        drop(_restore);

        let (service, _restore) = mock_service(
            AiSettings {
                enabled: true,
                endpoint: "http://127.0.0.1:9/v1".into(),
                model: "mock".into(),
                ..Default::default()
            },
            false,
        );
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<AcceptedHarness>());
        cfg.viewport = Size::new(px(460.), px(520.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:application-agent-state-unavailable")?;
        app.wait_for("Service unavailable")?;
        assert_eq!(
            app.screen().count("id:application-agent-state-supported")?,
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
                    store::ai::run_agent("Sensitive project content");
                })
                .test_id("application-agent-direct-run"),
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
    fn run_agent_refuses_project_content_before_agreement_acceptance() -> Result<(), String> {
        let (service, _restore) = mock_service(
            AiSettings {
                enabled: true,
                endpoint: "http://127.0.0.1:9/v1".into(),
                model: "mock".into(),
                ..Default::default()
            },
            true,
        );
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<GateHarness>());
        cfg.viewport = Size::new(px(460.), px(220.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:application-agent-direct-run")?;
        app.press("id:application-agent-direct-run")?;
        app.wait_for("text:/Accept the Application Agent first-use agreement/")?;
        app.wait_for("text:/turns:0/")?;
        assert_eq!(service.calls.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[test]
    fn accepted_agreement_without_a_host_service_reports_unavailable() -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<AcceptedHarness>());
        cfg.viewport = Size::new(px(460.), px(520.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:application-agent-state-unavailable")?;
        app.wait_for("text:/The Application Agent service is unavailable/")?;
        Ok(())
    }

    #[test]
    fn parses_intent_declarations_with_source_lines() {
        let text = r#"{
          "module": {
            "name": "entry",
            "insightIntents": [
              { "intentName": "ShowWeather", "domain": "app" },
              { "intentName": "PlayMusic" }
            ]
          }
        }"#;
        let items = parse_intents(text, Path::new("entry/src/main/module.json5"));
        assert_eq!(
            items
                .iter()
                .map(|item| (item.name.as_str(), item.line))
                .collect::<Vec<_>>(),
            [("ShowWeather", 5), ("PlayMusic", 6)]
        );
        assert!(parse_intents(r#"{"module":{"name":"entry"}}"#, Path::new("mod.json5")).is_empty());
    }
}
