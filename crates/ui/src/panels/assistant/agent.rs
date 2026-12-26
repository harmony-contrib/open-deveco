use super::*;
use ai::agent::decide;

fn source_badge(key: &'static str, on_muted: bool) -> View {
    let badge = view()
        .px_1()
        .py(px(1.))
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().border)
        .child(muted(tr(key)));
    if on_muted {
        badge.bg(|| theme().background)
    } else {
        badge.bg(|| theme().muted)
    }
}

pub(super) fn calls(index: usize) -> impl IntoElement {
    let cards = computed(move || {
        chat().with(|s| {
            s.turns
                .get(index)
                .map(|t| t.calls.clone())
                .unwrap_or_default()
        })
    });
    dynamic(move || {
        cards
            .get()
            .into_iter()
            .enumerate()
            .map(|(idx, item)| {
                let name = if item.name.is_empty() {
                    text(tr("agent.unnamed_tool"))
                } else {
                    text(item.name)
                };
                let mut card = row()
                    .test_id(&format!("agent-call-{idx}"))
                    .w_full()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(5.))
                    .bg(|| theme().muted)
                    .child(lucide_icon(Lucide::Wrench, 13., || {
                        color(theme().muted_foreground)
                    }))
                    .child(
                        name.text_size(px(12.))
                            .text_color(|| theme().foreground)
                            .flex_1()
                            .min_w(px(0.))
                            .truncate(),
                    );
                if let Some(source) = item.source {
                    card = card.child(
                        source_badge(source, true).test_id(&format!("agent-call-source-{idx}")),
                    );
                }
                card.child(muted(tr(item.status))).into_element()
            })
            .collect::<Vec<_>>()
    })
}

pub(super) fn consent() -> impl IntoElement {
    let pending = computed(|| chat().with(|s| s.consent.as_ref().map(|item| item.id)));
    let focus_gen = computed(|| chat().with(|s| s.focus_consent));
    let last_focus = signal(0u64);
    dynamic(move || {
        let Some(id) = pending.get() else {
            return vec![];
        };
        let Some(item) = chat().with_untracked(|s| s.consent.clone()) else {
            return vec![];
        };
        let allow_btn = element_ref();
        let focus_seq = focus_gen.get();
        if focus_seq != 0 && focus_seq != last_focus.get_untracked() {
            last_focus.set(focus_seq);
            nsh_core::element::after_render(move || allow_btn.focus());
        }
        let mut head = row().w_full().gap_2().child(
            text(tr("agent.confirm"))
                .text_size(px(12.))
                .text_color(|| theme().foreground)
                .font_weight(FontWeight::SEMIBOLD)
                .flex_1()
                .min_w(px(0.)),
        );
        if let Some(source) = item.source {
            head = head.child(source_badge(source, false).test_id("agent-consent-source"));
        }
        let tool = if item.name.is_empty() {
            text(tr("agent.unnamed_tool"))
        } else {
            text(item.name)
        };
        vec![
            col()
                .test_id("agent-consent")
                .p_2()
                .gap_1()
                .rounded(px(6.))
                .bg(|| theme().background)
                .border_1()
                .border_color(|| theme().ring)
                .child(head)
                .child(
                    view().w_full().test_id("agent-consent-tool").child(
                        tool.text_size(px(12.5))
                            .text_color(|| theme().foreground)
                            .w_full(),
                    ),
                )
                .child(
                    scroll().w_full().max_h(px(142.)).child(
                        text(item.details)
                            .text_size(px(12.))
                            .text_color(|| theme().foreground)
                            .w_full(),
                    ),
                )
                .child(
                    row()
                        .w_full()
                        .justify_end()
                        .child(
                            secondary_button(tr("mcp.deny"), move || decide(id, false))
                                .test_id("agent-deny"),
                        )
                        .child(
                            primary_button(tr("mcp.allow"), move || decide(id, true))
                                .element_ref(&allow_btn)
                                .test_id("agent-allow"),
                        ),
                )
                .into_element(),
        ]
    })
}

pub(super) fn secondary_consent() -> impl IntoElement {
    let pending = computed(|| chat().with(|s| s.consent.as_ref().map(|item| item.id)));
    dynamic(move || {
        let Some(id) = pending.get() else {
            return vec![];
        };
        let Some(item) = chat().with_untracked(|s| s.consent.clone()) else {
            return vec![];
        };
        let mut head = row()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .child(lucide_icon(Lucide::TriangleExclamationPoint, 13., || {
                color(crate::theme::warning())
            }))
            .child(
                text(tr("ai.approval_pending_title"))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground)
                    .flex_1()
                    .min_w(px(0.)),
            );
        if let Some(source) = item.source {
            head =
                head.child(source_badge(source, false).test_id("agent-secondary-consent-source"));
        }
        let tool_name = if item.name.is_empty() {
            text(tr("agent.unnamed_tool"))
        } else {
            text(item.name)
        };
        vec![
            col()
                .test_id("agent-secondary-consent")
                .mx_2()
                .mt_1()
                .p_2()
                .gap_1()
                .rounded(px(6.))
                .border_1()
                .border_color(|| crate::theme::warning().opacity(0.45))
                .bg(|| crate::theme::warning().opacity(0.10))
                .child(head)
                .child(
                    view()
                        .w_full()
                        .test_id("agent-secondary-consent-tool")
                        .child(
                            tool_name
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(|| theme().foreground)
                                .w_full()
                                .truncate(),
                        ),
                )
                .child(
                    text(tr("ai.approval_pending_hint"))
                        .text_size(px(11.5))
                        .whitespace_normal()
                        .text_color(|| theme().muted_foreground)
                        .w_full(),
                )
                .child(
                    row()
                        .w_full()
                        .flex_wrap()
                        .justify_end()
                        .gap_1()
                        .child(
                            secondary_button(tr("ai.stop"), ai::stop)
                                .test_id("agent-secondary-stop"),
                        )
                        .child(
                            secondary_button(tr("mcp.deny"), move || decide(id, false))
                                .test_id("agent-secondary-deny"),
                        )
                        .child(
                            primary_button(tr("ai.approval_view"), ai::view_consent)
                                .test_id("agent-secondary-view"),
                        ),
                )
                .into_element(),
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        services::{default_services, set_app_services},
        store::mcp::test_support::{TestServiceGuard, install_test_service},
    };
    use nsh_core::platform::{ColorScheme, Os};
    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreError, CoreResult,
        ai::{AiProvider, AiRequest, AiService, AiSettings, McpTool},
        mcp::{AgentSession, Approval, Service, Session, Settings, Tool, View},
    };
    use std::{
        collections::BTreeSet,
        sync::{Arc, Mutex, atomic::AtomicBool},
        time::Duration,
    };

    struct Restore {
        services: AppServices,
        _mcp: TestServiceGuard,
    }

    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.services.clone());
        }
    }

    struct MockAgent {
        allow_second: bool,
        remote_calls: Arc<Mutex<Vec<String>>>,
        local_calls: Arc<Mutex<Vec<String>>>,
    }

    impl AgentSession for MockAgent {
        fn tools(&self) -> Vec<McpTool> {
            vec![McpTool {
                name: "read_file".into(),
                description: String::new(),
                input_schema: "{}".into(),
            }]
        }

        fn call(&self, name: &str, args: &str, _: &AtomicBool) -> CoreResult<String> {
            self.local_calls
                .lock()
                .unwrap()
                .push(format!("{name}:{args}"));
            Ok("workspace-content".into())
        }

        fn decide(&self, _: u64, _: bool) {}

        fn stop(&self) {}

        fn poll(&self, _: &mut dyn FnMut() -> View) -> Option<Approval> {
            None
        }
    }

    impl Service for MockAgent {
        fn agent(
            &self,
            _: open_deveco_core::ProjectInfo,
            _: BTreeSet<String>,
        ) -> CoreResult<Arc<dyn AgentSession>> {
            Ok(Arc::new(Self {
                allow_second: self.allow_second,
                remote_calls: self.remote_calls.clone(),
                local_calls: self.local_calls.clone(),
            }))
        }

        fn clients(&self) -> Vec<&'static str> {
            Vec::new()
        }

        fn tools(&self) -> Vec<Tool> {
            Vec::new()
        }

        fn start(
            &self,
            _: open_deveco_core::ProjectInfo,
            _: Settings,
        ) -> CoreResult<Arc<dyn Session>> {
            Err(CoreError::NotImplemented("test"))
        }
    }

    impl AiProvider for MockAgent {
        fn stream(&self, _: &AiRequest, _: &AtomicBool, _: &mut dyn FnMut(&str)) -> CoreResult<()> {
            Ok(())
        }

        fn tools(&self, _: &AtomicBool) -> CoreResult<Vec<McpTool>> {
            Ok(vec![
                McpTool {
                    name: "docs.search".into(),
                    description: String::new(),
                    input_schema: "{}".into(),
                },
                McpTool {
                    name: "docs_search".into(),
                    description: String::new(),
                    input_schema: "{}".into(),
                },
                McpTool {
                    name: "broken.schema".into(),
                    description: String::new(),
                    input_schema: r#"{"type":"string"}"#.into(),
                },
                McpTool {
                    name: String::new(),
                    description: String::new(),
                    input_schema: "{}".into(),
                },
            ])
        }

        fn agent(
            &self,
            _: &AiRequest,
            _: &AtomicBool,
            tools: &[McpTool],
            emit: &mut dyn FnMut(&str),
            call: &mut dyn FnMut(&str, &str) -> CoreResult<String>,
        ) -> CoreResult<()> {
            let dotted = tools
                .iter()
                .find(|t| t.name.starts_with("mcp_docs_search_"))
                .expect("aliased docs.search")
                .name
                .clone();
            emit(&call("read_file", "{}")?);
            emit(&call(&dotted, r#"{"q":"arkts"}"#)?);
            let second = call("mcp_docs_search", r#"{"q":"clean"}"#);
            if self.allow_second {
                emit(&second?);
            } else {
                second?;
            }
            Ok(())
        }

        fn call_tool(&self, name: &str, _: &str, _: &AtomicBool) -> CoreResult<String> {
            self.remote_calls.lock().unwrap().push(name.to_owned());
            Ok(format!("ok:{name}"))
        }
    }

    struct MockAi(Arc<MockAgent>);

    impl AiService for MockAi {
        fn provider(&self) -> CoreResult<Arc<dyn AiProvider>> {
            Ok(self.0.clone())
        }

        fn settings(&self) -> AiSettings {
            AiSettings {
                enabled: true,
                model: "mock".into(),
                mcp_endpoint: "http://127.0.0.1:1".into(),
                ..Default::default()
            }
        }

        fn configure(&self, _: AiSettings, _: String) -> CoreResult<()> {
            Ok(())
        }
    }

    #[component]
    fn AgentHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        ai::reset();
        chat().update(|c| {
            c.agent = true;
            c.prompt = "Use workspace and mixed MCP tools".into();
        });
        let _poll = set_interval(Duration::from_millis(10), ai::poll);
        col()
            .p_2()
            .gap_2()
            .bg(|| theme().background)
            .child(primary_button("Submit Agent", ai::send).test_id("agent-test-submit"))
            .child(secondary_button("Reset Agent", ai::reset).test_id("agent-test-reset"))
            .child(calls(0))
            .child(consent())
            .child(
                text(|| {
                    chat().with(|c| {
                        let done = c.turns.first().is_some_and(|t| t.complete);
                        format!("State:{done}:{}", c.error)
                    })
                })
                .test_id("agent-test-state"),
            )
    }

    #[test]
    fn consent_and_activity_cards_show_original_tool_and_source_in_light_and_dark()
    -> Result<(), String> {
        let mut light_consent_bg = None;
        let mut light_card_bg = None;
        let mut dark_consent_bg = None;
        let mut dark_card_bg = None;

        for (index, scheme) in [ColorScheme::Light, ColorScheme::Dark]
            .into_iter()
            .enumerate()
        {
            let allow_second = index == 0;
            let remote_calls = Arc::new(Mutex::new(Vec::new()));
            let local_calls = Arc::new(Mutex::new(Vec::new()));
            let service = Arc::new(MockAgent {
                allow_second,
                remote_calls: remote_calls.clone(),
                local_calls: local_calls.clone(),
            });
            let old = default_services();
            let _restore = Restore {
                services: old.clone(),
                _mcp: install_test_service(service.clone()),
            };
            set_app_services(AppServices {
                ai: Some(Arc::new(MockAi(service))),
                ..old
            });

            let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<AgentHarness>());
            cfg.environment.os = Os::MacOs;
            cfg.environment.color_scheme = scheme;
            cfg.viewport = nsh_engine::Size::new(px(460.), px(640.));
            let mut ui = Headless::start(cfg).unwrap();

            ui.wait_for("id:agent-test-submit")?;
            ui.press("id:agent-test-submit")?;

            ui.wait_for("id:agent-consent-tool >> text:docs.search")?;
            assert!(
                ui.screen()
                    .matches("id:agent-consent-source >> text:External MCP")?
            );
            assert!(
                ui.screen()
                    .matches("id:agent-call-0 >> text:broken.schema")?
            );
            assert!(ui.screen().matches("id:agent-call-0 >> text:Unavailable")?);
            assert!(
                ui.screen()
                    .matches("id:agent-call-1 >> text:(Unnamed tool)")?
            );
            assert!(ui.screen().matches("id:agent-call-2 >> text:read_file")?);
            assert!(
                ui.screen()
                    .matches("id:agent-call-source-2 >> text:Workspace")?
            );
            assert!(ui.screen().matches("id:agent-call-3 >> text:docs.search")?);
            assert!(
                ui.screen()
                    .matches("id:agent-call-source-3 >> text:External MCP")?
            );

            let consent_bg = ui
                .screen()
                .view_style("id:agent-consent")?
                .unwrap()
                .background_color;
            let card_bg = ui
                .screen()
                .view_style("id:agent-call-3")?
                .unwrap()
                .background_color;
            if scheme == ColorScheme::Light {
                light_consent_bg = consent_bg;
                light_card_bg = card_bg;
            } else {
                dark_consent_bg = consent_bg;
                dark_card_bg = card_bg;
            }

            ui.wait_for("id:agent-allow")?;
            ui.press("id:agent-allow")?;

            ui.wait_for("id:agent-consent-tool >> text:docs_search")?;
            assert!(
                ui.screen()
                    .matches("id:agent-consent-source >> text:External MCP")?
            );
            if allow_second {
                ui.wait_for("id:agent-allow")?;
                ui.press("id:agent-allow")?;
                ui.wait_for("text:State:true:")?;
                assert!(ui.screen().matches("id:agent-call-4 >> text:Completed")?);
                assert_eq!(
                    *remote_calls.lock().unwrap(),
                    ["docs.search", "docs_search"]
                );
            } else {
                ui.wait_for("id:agent-deny")?;
                ui.press("id:agent-deny")?;
                ui.wait_for("id:agent-call-4 >> text:Failed")?;
                assert_eq!(*remote_calls.lock().unwrap(), ["docs.search"]);
            }
            assert_eq!(*local_calls.lock().unwrap(), ["read_file:{}"]);
            ui.press("id:agent-test-reset")?;
            ui.wait_for("text:State:false:")?;
        }

        assert_ne!(light_consent_bg, dark_consent_bg);
        assert_ne!(light_card_bg, dark_card_bg);
        Ok(())
    }
}
