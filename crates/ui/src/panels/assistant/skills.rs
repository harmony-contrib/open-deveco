//! Read-only skill catalog shown in the assistant title bar Skills entry.
use super::*;
use crate::{
    controls::{badge_pill, popup_key},
    store::ai::skills,
};
use open_deveco_core::ai::{AssistantSkill, SkillAvailability, SkillSource};

fn source_key(source: SkillSource) -> &'static str {
    match source {
        SkillSource::Project => "ai.skill_project",
        SkillSource::Global => "ai.skill_global",
    }
}

fn availability_key(availability: SkillAvailability) -> &'static str {
    match availability {
        SkillAvailability::Available => "ai.skill_available",
        SkillAvailability::MissingFile => "ai.skill_missing",
        SkillAvailability::Invalid => "ai.skill_invalid",
        SkillAvailability::Unreadable => "ai.skill_unreadable",
    }
}

fn matches(skill: &AssistantSkill, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let source = nsh_core::t!(source_key(skill.source)).to_lowercase();
    skill.name.to_lowercase().contains(&query)
        || skill.description.to_lowercase().contains(&query)
        || skill.location.to_lowercase().contains(&query)
        || source.contains(&query)
}

pub(super) fn panel() -> impl IntoElement {
    let query = signal(String::new());
    let revision = signal(0u64);
    let catalog = computed(move || {
        revision.get();
        skills::list()
    });
    let filtered = computed(move || {
        let query = query.get();
        match catalog.get() {
            Ok(items) => items
                .into_iter()
                .filter(|skill| matches(skill, &query))
                .collect::<Vec<_>>(),
            Err(_) => Vec::new(),
        }
    });
    popup_key("escape", || ai::page(Page::Chat));
    col()
        .test_id("assistant-skills-panel")
        .p_3()
        .gap_2()
        .child(label(tr("ai.skills")))
        .child(muted(tr("ai.skills_hint")))
        .child(
            row()
                .w_full()
                .flex_wrap()
                .child(
                    text_field()
                        .test_id("assistant-skills-search")
                        .flex_1()
                        .placeholder(tr_string("ai.skills_search"))
                        .value(move || query.get())
                        .on_change(move |value: &str| query.set(value.to_owned())),
                )
                .child(
                    icon_button(
                        Lucide::RotateCw,
                        tr("ai.skills_refresh"),
                        || false,
                        move || {
                            revision.update(|value| *value = value.wrapping_add(1));
                        },
                    )
                    .test_id("assistant-skills-refresh"),
                ),
        )
        .child(when(
            move || !ai::settings().enabled,
            || {
                col()
                    .test_id("assistant-skills-off")
                    .gap_1()
                    .child(muted(tr("ai.skills_off")))
                    .child(
                        secondary_button(tr("ai.configure"), || ai::page(Page::Model))
                            .test_id("assistant-skills-configure"),
                    )
            },
        ))
        .child(muted(tr("ai.skills_readonly")))
        .child(scroll().w_full().max_h(px(360.)).child(dynamic(move || {
            let catalog_result = catalog.get();
            let items = filtered.get();
            let mut list = col().gap_1();
            match catalog_result {
                Err(error) => {
                    list = list.child(
                        col()
                            .test_id("assistant-skills-error")
                            .gap_0p5()
                            .child(
                                text(tr("ai.skills_error"))
                                    .text_size(px(12.))
                                    .text_color(|| theme().destructive),
                            )
                            .child(muted(error)),
                    );
                }
                Ok(all) if all.is_empty() => {
                    list = list.child(
                        col()
                            .test_id("assistant-skills-empty")
                            .gap_1()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(|| theme().border)
                            .p_2()
                            .child(label(tr("ai.skills_empty")))
                            .child(muted(tr("ai.skills_guide")))
                            .child(
                                secondary_button(tr("ai.configure"), || ai::page(Page::Model))
                                    .test_id("assistant-skills-empty-configure"),
                            ),
                    );
                }
                Ok(_) if items.is_empty() => {
                    list = list.child(
                        col()
                            .test_id("assistant-skills-no-match")
                            .child(muted(tr("ai.skills_no_match"))),
                    );
                }
                Ok(_) => {}
            }
            for (index, skill) in items.into_iter().enumerate() {
                let name = SharedString::from(skill.name);
                let description = SharedString::from(skill.description);
                let location = SharedString::from(skill.location);
                let source = source_key(skill.source);
                let enabled = skill.enabled;
                let availability = skill.availability;
                let tone = move || {
                    if availability != SkillAvailability::Available {
                        theme().destructive
                    } else if enabled {
                        theme().ring
                    } else {
                        theme().muted_foreground
                    }
                };
                list = list.child(
                    col()
                        .test_id(&format!("assistant-skill-{index}"))
                        .gap_1()
                        .rounded(px(5.))
                        .border_1()
                        .border_color(|| theme().border)
                        .p_2()
                        .child(
                            row()
                                .w_full()
                                .flex_wrap()
                                .child(lucide_icon(Lucide::Blocks, 13., || {
                                    color(theme().muted_foreground)
                                }))
                                .child(
                                    text(name)
                                        .flex_1()
                                        .min_w(px(0.))
                                        .truncate()
                                        .text_size(px(12.5))
                                        .text_color(|| theme().foreground),
                                )
                                .child(badge_pill(tr(source), || theme().muted_foreground))
                                .child(badge_pill(
                                    tr(if enabled {
                                        "ai.skill_enabled"
                                    } else {
                                        "ai.skill_disabled"
                                    }),
                                    move || {
                                        if enabled {
                                            theme().ring
                                        } else {
                                            theme().muted_foreground
                                        }
                                    },
                                ))
                                .child(badge_pill(tr(availability_key(availability)), tone)),
                        )
                        .child(
                            text(description)
                                .text_size(px(11.5))
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(muted(location)),
                );
            }
            list.into_element()
        })))
}

#[cfg(test)]
mod tests {
    use super::super::panel;
    use nsh_core::prelude::*;
    use open_deveco_core::{
        AppServices, CoreError, CoreResult,
        ai::{AiService, AiSettings, AssistantSkill, SkillAvailability, SkillSource},
    };
    use std::{
        path::Path,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };

    struct SkillsMock {
        skills: Vec<AssistantSkill>,
        enabled: bool,
        skills_calls: AtomicUsize,
        provider_calls: AtomicUsize,
        configure_calls: AtomicUsize,
    }

    impl SkillsMock {
        fn new(skills: Vec<AssistantSkill>, enabled: bool) -> Self {
            Self {
                skills,
                enabled,
                skills_calls: AtomicUsize::new(0),
                provider_calls: AtomicUsize::new(0),
                configure_calls: AtomicUsize::new(0),
            }
        }
    }

    impl AiService for SkillsMock {
        fn provider(&self) -> CoreResult<Arc<dyn open_deveco_core::ai::AiProvider>> {
            self.provider_calls.fetch_add(1, Ordering::SeqCst);
            Err(CoreError::NotImplemented("skills test"))
        }
        fn settings(&self) -> AiSettings {
            AiSettings {
                enabled: self.enabled,
                ..Default::default()
            }
        }
        fn configure(&self, _: AiSettings, _: String) -> CoreResult<()> {
            self.configure_calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn skills(&self, _: Option<&Path>) -> CoreResult<Vec<AssistantSkill>> {
            self.skills_calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.skills.clone())
        }
    }

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    fn install(skills: Vec<AssistantSkill>, enabled: bool) -> (Arc<SkillsMock>, Restore) {
        let old = crate::services::default_services();
        let mock = Arc::new(SkillsMock::new(skills, enabled));
        crate::services::set_app_services(AppServices {
            ai: Some(mock.clone()),
            ..old.clone()
        });
        (mock, Restore(old))
    }

    fn skill(name: &str, enabled: bool, availability: SkillAvailability) -> AssistantSkill {
        AssistantSkill {
            name: name.to_owned(),
            description: format!("{name} description"),
            source: SkillSource::Project,
            location: format!(".codegenie/skills/{name}/SKILL.md"),
            enabled,
            availability,
        }
    }

    #[component]
    fn SkillsHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::workbench::bind(false);
        panel()
    }

    fn start() -> Result<nsh_testing::Headless, String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SkillsHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(520.), px(820.));
        nsh_testing::Headless::start(config).map_err(|error| error.to_string())
    }

    #[test]
    fn skills_entry_lists_statuses_and_filters_without_running_tasks() -> Result<(), String> {
        let (mock, _restore) = install(
            vec![
                skill("alpha", true, SkillAvailability::Available),
                skill("beta", false, SkillAvailability::Available),
                skill("broken", true, SkillAvailability::MissingFile),
            ],
            true,
        );
        let mut ui = start()?;
        ui.wait_for("id:assistant-prompt")?;
        ui.press("id:assistant-skills")?;
        ui.wait_for("id:assistant-skills-search")?;
        ui.wait_for("alpha")?;
        ui.wait_for("beta")?;
        ui.wait_for("broken")?;
        ui.wait_for("Enabled")?;
        ui.wait_for("Disabled")?;
        ui.wait_for("Available")?;
        ui.wait_for("Missing SKILL.md")?;
        ui.type_text("id:assistant-skills-search", "beta")?;
        ui.wait_for_gone("alpha", Duration::from_secs(1))?;
        assert!(ui.screen().shows("beta"));
        ui.clear("id:assistant-skills-search")?;
        ui.wait_for("alpha")?;
        assert!(mock.skills_calls.load(Ordering::SeqCst) >= 1);
        assert_eq!(mock.provider_calls.load(Ordering::SeqCst), 0);
        assert_eq!(mock.configure_calls.load(Ordering::SeqCst), 0);
        assert!(!ui.screen().shows("AI service unavailable"));
        Ok(())
    }

    #[test]
    fn empty_skills_show_configuration_guidance_and_assistant_state() -> Result<(), String> {
        let (mock, _restore) = install(Vec::new(), false);
        let mut ui = start()?;
        ui.wait_for("id:assistant-prompt")?;
        ui.press("id:assistant-skills")?;
        ui.wait_for("id:assistant-skills-empty")?;
        ui.wait_for("No skills found")?;
        ui.wait_for("id:assistant-skills-off")?;
        assert!(
            ui.screen()
                .texts()
                .iter()
                .any(|text| text.contains(".codegenie/skills/<name>/"))
        );
        assert!(
            ui.screen()
                .texts()
                .iter()
                .any(|text| text.contains("SKILL.md needs YAML frontmatter"))
        );
        ui.press("id:assistant-skills-empty-configure")?;
        ui.wait_for("API base URL")?;
        assert_eq!(mock.configure_calls.load(Ordering::SeqCst), 0);
        ui.press("id:assistant-close")?;
        ui.wait_for("id:assistant-prompt")?;
        Ok(())
    }

    #[test]
    fn shortcut_opens_skills_and_escape_or_close_returns_to_chat() -> Result<(), String> {
        let (mock, _restore) = install(
            vec![skill("alpha", true, SkillAvailability::Available)],
            true,
        );
        let mut ui = start()?;
        ui.wait_for("id:assistant-prompt")?;
        ui.press_key("ctrl+alt+shift+k")?;
        ui.wait_for("id:assistant-skills-search")?;
        assert!(mock.skills_calls.load(Ordering::SeqCst) >= 1);
        ui.press_key("escape")?;
        ui.wait_for("id:assistant-prompt")?;
        ui.wait_for_gone("id:assistant-skills-search", Duration::from_secs(1))?;
        ui.press("id:assistant-skills")?;
        ui.wait_for("id:assistant-skills-search")?;
        ui.press("id:assistant-close")?;
        ui.wait_for("id:assistant-prompt")?;
        Ok(())
    }
}
