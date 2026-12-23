//! Right-side Application Agent tool window. Project-level agent tasks run
//! through the configured AI provider and local workspace tools; no proprietary
//! cloud agent service is impersonated.
use crate::{
    controls::{inline_input, primary_button, secondary_button},
    i18n::{tr, tr_string},
    services::app_services,
    store::{self, RightPanelTab},
};
use nsh_base::theme;
use nsh_core::prelude::*;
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

fn body() -> View {
    let draft = signal(String::new());
    let configured = computed(store::ai::configured_ready);
    let busy = computed(store::ai::busy);
    let latest = computed(latest_turn);
    let intents = computed(insight_intents);
    let mut col = view().w_full().min_w(px(0.)).flex_col().gap_2().p_3();
    col = col.child(when(
        move || !configured.get(),
        || {
            view()
                .w_full()
                .flex_col()
                .gap_2()
                .child(super::error_banner(|| {
                    tr("application_agent.not_configured")()
                }))
                .child(
                    secondary_button(tr("application_agent.configure"), || {
                        store::select_settings_page(store::SettingsPage::Assistant)
                    })
                    .test_id("application-agent-configure"),
                )
        },
    ));
    col = col
        .child(
            text(tr("application_agent.notice"))
                .w_full()
                .text_size(px(11.5))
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
                .text_color(|| theme().muted_foreground),
        );
    col
}

pub(crate) fn panel() -> impl IntoElement {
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
        .child(scroll().flex_1().w_full().min_h(px(0.)).child(body()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn PanelHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        view()
            .size_full()
            .flex_col()
            .child(panel())
            .child(crate::controls::floating_context_menu_layer())
    }

    #[test]
    fn panel_reports_not_configured_and_empty_intent_state() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PanelHarness>());
        cfg.viewport = nsh_engine::Size::new(px(460.), px(780.));
        let mut app = nsh_testing::Headless::start(cfg).unwrap();
        app.wait_for("Application Agent")?;
        app.wait_for("id:application-agent-configure")?;
        app.wait_for("id:application-agent-intents-empty")?;
        app.wait_for("AI Assistant is not configured. Configure a provider before running the Application Agent.")?;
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
