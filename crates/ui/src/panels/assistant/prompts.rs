//! Custom prompt template manager stored with assistant settings.
use super::*;
use crate::controls::{inline_input, text_field};
use open_deveco_core::ai::{AiSettings, PromptTemplate};

fn save(templates: Vec<PromptTemplate>, status: Signal<String>) {
    let Some(service) = app_services().ai else {
        status.set(nsh_core::t!("ai.unavailable"));
        return;
    };
    let settings = AiSettings {
        prompt_templates: templates,
        ..service.settings()
    };
    crate::plugins::background_task(
        move |_| {
            service
                .configure(settings, String::new())
                .map_err(|error| error.to_string())
        },
        move |result| match result {
            Ok(()) => {
                ai::configured(false, chat().with_untracked(|c| c.inline));
                status.set(nsh_core::t!("ai.prompt_saved"));
            }
            Err(error) => status.set(error),
        },
    );
}

pub(super) fn panel() -> impl IntoElement {
    let templates = computed(|| ai::settings().prompt_templates);
    let name = signal(String::new());
    let prompt = signal(String::new());
    let status = signal(String::new());
    let create = move || {
        let name_value = name.get_untracked().trim().to_owned();
        let prompt_value = prompt.get_untracked().trim().to_owned();
        if name_value.is_empty()
            || name_value.len() > 80
            || name_value.chars().any(char::is_control)
        {
            status.set(nsh_core::t!("ai.prompt_invalid_name"));
            return;
        }
        if prompt_value.is_empty() || prompt_value.len() > 8000 {
            status.set(nsh_core::t!("ai.prompt_invalid_prompt"));
            return;
        }
        let mut list = templates.get_untracked();
        if list
            .iter()
            .any(|template| template.name.eq_ignore_ascii_case(&name_value))
        {
            status.set(nsh_core::t!("ai.prompt_duplicate"));
            return;
        }
        list.push(PromptTemplate {
            name: name_value,
            prompt: prompt_value,
        });
        status.set(String::new());
        save(list, status);
    };
    col()
        .p_3()
        .gap_2()
        .child(label(tr("ai.prompts")))
        .child(muted(tr("ai.prompts_hint")))
        .child(
            col()
                .gap_2()
                .rounded(px(6.))
                .p_2()
                .border_1()
                .border_color(|| theme().border)
                .child(
                    text_field()
                        .test_id("prompt-name")
                        .w_full()
                        .placeholder(tr_string("ai.prompt_name"))
                        .value(move || name.get())
                        .on_change(move |value: &str| name.set(value.to_owned())),
                )
                .child(
                    inline_input()
                        .test_id("prompt-text")
                        .w_full()
                        .h(px(82.))
                        .multiline(true)
                        .placeholder(tr_string("ai.prompt_template"))
                        .value(move || prompt.get())
                        .on_change(move |value: &str| prompt.set(value.to_owned())),
                )
                .child(
                    row().child(
                        primary_button(tr("ai.prompt_create"), create)
                            .test_id("prompt-create")
                            .disabled(move || {
                                name.with(|v| v.trim().is_empty())
                                    || prompt.with(|v| v.trim().is_empty())
                            }),
                    ),
                ),
        )
        .child(label(move || status.get()))
        .child(dynamic(move || {
            let items = templates.get();
            if items.is_empty() {
                return muted(tr("ai.prompt_empty")).into_element();
            }
            let mut list = col().gap_1();
            for (index, template) in items.into_iter().enumerate() {
                let use_prompt = template.prompt.clone();
                let remaining = templates.with_untracked(|all| {
                    all.iter()
                        .enumerate()
                        .filter(|(i, _)| *i != index)
                        .map(|(_, item)| item.clone())
                        .collect::<Vec<_>>()
                });
                let preview: SharedString = template
                    .prompt
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(120)
                    .collect::<String>()
                    .into();
                list = list.child(
                    col()
                        .gap_1()
                        .rounded(px(5.))
                        .border_1()
                        .border_color(|| theme().border)
                        .p_2()
                        .child(
                            text(SharedString::from(template.name))
                                .text_size(px(12.5))
                                .text_color(|| theme().foreground),
                        )
                        .child(
                            text(preview)
                                .text_size(px(11.5))
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(
                            row()
                                .child(
                                    secondary_button(tr("ai.prompt_use"), move || {
                                        chat().update(|c| {
                                            c.prompt = use_prompt.clone();
                                            c.page = Page::Chat;
                                        })
                                    })
                                    .test_id(&format!("prompt-use-{index}")),
                                )
                                .child(
                                    secondary_button(tr("ai.prompt_delete"), move || {
                                        status.set(String::new());
                                        save(remaining.clone(), status);
                                    })
                                    .test_id(&format!("prompt-delete-{index}")),
                                ),
                        ),
                );
            }
            list.into_element()
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::ai::{Page, chat};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreError, CoreResult,
        ai::{AiProvider, AiRequest, AiService, AiSettings, McpTool},
    };
    use std::sync::{Arc, Mutex, atomic::AtomicBool};

    struct NoProvider;
    impl AiProvider for NoProvider {
        fn stream(&self, _: &AiRequest, _: &AtomicBool, _: &mut dyn FnMut(&str)) -> CoreResult<()> {
            Err(CoreError::NotImplemented("prompt test"))
        }
        fn tools(&self, _: &AtomicBool) -> CoreResult<Vec<McpTool>> {
            Ok(Vec::new())
        }
        fn call_tool(&self, _: &str, _: &str, _: &AtomicBool) -> CoreResult<String> {
            Err(CoreError::NotImplemented("prompt test"))
        }
    }

    struct MockService {
        settings: Mutex<AiSettings>,
    }

    impl AiService for MockService {
        fn provider(&self) -> CoreResult<Arc<dyn AiProvider>> {
            Ok(Arc::new(NoProvider))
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

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        view()
            .size_full()
            .flex_col()
            .child(panel())
            .child(text(|| {
                chat().with(|c| {
                    format!(
                        "Loaded:{}:{}",
                        if c.page == Page::Chat {
                            "chat"
                        } else {
                            "other"
                        },
                        c.prompt
                    )
                })
            }))
            .child(crate::controls::secondary_button("Clear prompt", || {
                chat().update(|c| {
                    c.prompt.clear();
                    c.page = Page::Chat;
                });
            }))
    }

    #[test]
    fn templates_create_use_and_delete_through_assistant_settings() -> Result<(), String> {
        let old = crate::services::default_services();
        let _restore = Restore(old.clone());
        let service = Arc::new(MockService {
            settings: Mutex::new(AiSettings {
                enabled: true,
                model: "mock".into(),
                ..Default::default()
            }),
        });
        crate::services::set_app_services(AppServices {
            ai: Some(service.clone()),
            ..old
        });
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        cfg.viewport = nsh_engine::Size::new(px(520.), px(780.));
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("id:prompt-name")?;
        ui.type_text("id:prompt-name", "Review")?;
        ui.type_text("id:prompt-text", "Review this change")?;
        ui.press("id:prompt-create")?;
        ui.wait_for("id:prompt-use-0")?;
        assert_eq!(service.settings().prompt_templates[0].name, "Review");
        ui.press("id:prompt-use-0")?;
        ui.wait_for("Loaded:chat:Review this change")?;
        ui.press("id:prompt-delete-0")?;
        ui.wait_for("No custom prompt templates yet.")?;
        assert!(service.settings().prompt_templates.is_empty());
        ui.press("Clear prompt")?;
        ui.wait_for("Loaded:chat:")?;
        Ok(())
    }
}
