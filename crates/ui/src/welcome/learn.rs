//! Learning resources are available before a workspace has been opened.
use super::*;
use crate::controls::{scope_chip, text_field};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Samples,
    Start,
    Reference,
    Keys,
}

pub(super) fn panel() -> impl IntoElement {
    panel_at(Page::Samples)
}

pub(super) fn start() -> impl IntoElement {
    panel_at(Page::Start)
}

fn panel_at(initial: Page) -> impl IntoElement {
    let page = signal(initial);
    view()
        .test_id("welcome.learn-panel")
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .w_full()
        .flex_col()
        .p_5()
        .gap_3()
        .child(
            text(tr("welcome.learn"))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(18.))
                .text_color(|| theme().foreground),
        )
        .child(
            view().w_full().flex_row().flex_wrap().gap_1().children(
                [
                    (Page::Samples, "learn.samples"),
                    (Page::Start, "learn.start"),
                    (Page::Reference, "learn.api"),
                    (Page::Keys, "learn.keys"),
                ]
                .map(|(tab, key)| {
                    scope_chip(tr(key), move || page.get() == tab, move || page.set(tab))
                        .test_id(key)
                }),
            ),
        )
        .child(dynamic(move || match page.get() {
            Page::Samples => samples::learn().into_element(),
            Page::Start => guide().into_element(),
            Page::Reference => reference().into_element(),
            Page::Keys => keys().into_element(),
        }))
}

fn guide() -> impl IntoElement {
    let steps = [
        (
            Lucide::Download,
            "health.sdk_manager",
            "learn.sdk",
            store::open_sdk_manager as fn(),
        ),
        (
            Lucide::Plus,
            "welcome.new_project",
            "learn.project",
            store::open_new_project_modal,
        ),
        (
            Lucide::Smartphone,
            "panels.device_title",
            "learn.run",
            store::open_device_window,
        ),
    ];
    scroll().flex_1().min_h(px(0.)).w_full().child(
        view()
            .w_full()
            .flex_col()
            .children(steps.into_iter().enumerate().map(
                |(i, (icon, title, description, action))| {
                    view()
                        .w_full()
                        .flex_row()
                        .items_start()
                        .gap_3()
                        .py_4()
                        .border_t_1()
                        .border_color(|| theme().border)
                        .child(
                            text((i + 1).to_string())
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(|| theme().ring),
                        )
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.))
                                .flex_col()
                                .items_start()
                                .gap_2()
                                .child(
                                    text(tr(description))
                                        .w_full()
                                        .text_size(px(13.))
                                        .line_height(px(20.))
                                        .text_color(|| theme().foreground),
                                )
                                .child(
                                    secondary_icon_button(icon, tr(title), action)
                                        .test_id(&format!("learn.step-{i}")),
                                ),
                        )
                },
            )),
    )
}

fn reference() -> impl IntoElement {
    let sdk = computed(|| store::current_toolchain().sdk_path);
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .gap_2()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(tr("source.api"))
                        .flex_1()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    secondary_icon_button(
                        Lucide::Settings,
                        tr("health.sdk_manager"),
                        store::open_sdk_manager,
                    )
                    .test_id("learn.sdk-manager"),
                ),
        )
        .child(dynamic(move || {
            if sdk.get().is_none_or(|path| path.trim().is_empty()) {
                return text(tr("learn.api_setup"))
                    .text_size(px(13.))
                    .text_color(|| theme().muted_foreground)
                    .into_element();
            }
            crate::panels::source::api().into_element()
        }))
}

fn keys() -> impl IntoElement {
    let filter = signal(String::new());
    let bindings = computed(|| {
        // bindings() visits all shortcuts of each action before moving to the next.
        crate::workbench::bindings()
            .chunk_by(|left, right| left.0.id == right.0.id)
            .map(|keys| {
                let action = keys[0].0;
                let displayed = keys
                    .iter()
                    .map(|(_, raw, _)| key_label(raw))
                    .collect::<Vec<_>>()
                    .join(" / ");
                let raw = keys
                    .iter()
                    .map(|(_, raw, _)| raw.as_str())
                    .collect::<Vec<_>>()
                    .join(" / ");
                (action.group, action.id, displayed, raw)
            })
            .collect::<Vec<_>>()
    });
    view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .flex_col()
        .gap_2()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text_field()
                        .flex_1()
                        .test_id("learn.filter")
                        .placeholder(tr_string("workbench.filter"))
                        .value(move || filter.get())
                        .on_change(move |value: &str| filter.set(value.into())),
                )
                .child(
                    secondary_icon_button(Lucide::Settings, tr("welcome.configure_action"), || {
                        store::select_settings_page(store::SettingsPage::Keymap)
                    })
                    .test_id("learn.configure"),
                ),
        )
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(dynamic(move || {
                    let query = filter.get().trim().to_lowercase();
                    let mut group = None;
                    let mut rows = view().w_full().flex_col().pb_4();
                    for (section, id, key, raw) in bindings.get() {
                        let action = nsh_core::t!(id);
                        let title = nsh_core::t!(section);
                        if !query.is_empty()
                            && ![&action, &title, &key, &raw]
                                .iter()
                                .any(|s| s.to_lowercase().contains(&query))
                        {
                            continue;
                        }
                        if group != Some(section) {
                            group = Some(section);
                            rows = rows.child(
                                text(title)
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .pt_3()
                                    .pb_1(),
                            );
                        }
                        rows = rows.child(
                            view()
                                .test_id(&format!("learn.action-{id}"))
                                .w_full()
                                .flex_row()
                                .gap_2()
                                .items_center()
                                .py_1()
                                .border_b_1()
                                .border_color(|| theme().border)
                                .child(text(action).flex_1().min_w(px(0.)).text_size(px(13.)))
                                .child(version_badge(key)),
                        );
                    }
                    if group.is_none() {
                        rows = rows.child(
                            view()
                                .w_full()
                                .flex_col()
                                .items_start()
                                .gap_2()
                                .p_3()
                                .child(
                                    text(tr("learn.keys_no_matches"))
                                        .text_size(px(13.))
                                        .text_color(|| theme().muted_foreground),
                                )
                                .child(
                                    secondary_button(tr("learn.keys_clear_filter"), move || {
                                        filter.set(String::new());
                                    })
                                    .test_id("learn.clear-filter"),
                                ),
                        );
                    }
                    rows
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;

    #[component]
    fn LearnFixture() -> impl IntoElement {
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        view()
            .size_full()
            .flex_col()
            .child(panel())
            .child(when(store::show_settings_modal, || {
                text(|| format!("{:?} open", store::settings_page()))
            }))
    }

    #[component]
    fn LearnLocaleFixture() -> impl IntoElement {
        crate::projects::test_scope();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(secondary_button("Lang En", || {
                        store::set_ui_language(crate::LanguageOption::En)
                    }))
                    .child(secondary_button("Lang ZhCn", || {
                        store::set_ui_language(crate::LanguageOption::ZhCn)
                    }))
                    .child(secondary_button("Lang ZhTw", || {
                        store::set_ui_language(crate::LanguageOption::ZhTw)
                    }))
                    .child(secondary_button("Lang Ru", || {
                        store::set_ui_language(crate::LanguageOption::Ru)
                    })),
            )
            .child(panel())
    }

    fn harness(height: f32) -> Headless {
        Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(610.), px(height)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LearnFixture>())
        })
        .expect("Learn")
    }

    #[test]
    fn samples_expand_with_the_window_and_reference_tabs_work_without_a_project()
    -> Result<(), String> {
        let list_height = |app: &Headless| -> Result<f32, String> {
            Ok(app
                .screen()
                .layout("id:learn.samples.list")?
                .unwrap()
                .bounds
                .size
                .height
                .0)
        };
        let short = {
            let mut app = harness(510.);
            app.wait_for("id:learn.samples.list")?;
            list_height(&app)?
        };
        let mut app = harness(800.);
        app.wait_for("id:learn.samples.list")?;
        assert!(short > 70. && list_height(&app)? > short + 240.);
        app.press("id:learn.start")?;
        app.wait_for("id:learn.step-1")?;
        app.press("id:learn.keys")?;
        app.wait_for("id:learn.filter")?;
        app.type_text("id:learn.filter", "command palette")?;
        app.wait_for("Command Palette")?;
        assert_eq!(app.screen().count("text:Command Palette")?, 1);
        app.press("id:learn.configure")?;
        app.wait_for("Keymap open")?;
        app.press("id:learn.api")?;
        app.press("id:learn.sdk-manager")?;
        app.wait_for("Sdk open")?;
        app.press("id:learn.samples")?;
        app.wait_for("id:learn.samples.list")
    }

    #[test]
    fn keymap_reference_filter_matches_actions_and_shortcuts_across_locales() -> Result<(), String>
    {
        let expected = [
            (
                crate::LanguageOption::En,
                "Lang En",
                "No matching actions or shortcuts.",
                "Clear filter",
            ),
            (
                crate::LanguageOption::ZhCn,
                "Lang ZhCn",
                "没有匹配的操作或快捷键。",
                "清除筛选",
            ),
            (
                crate::LanguageOption::ZhTw,
                "Lang ZhTw",
                "沒有相符的動作或快速鍵。",
                "清除篩選",
            ),
            (
                crate::LanguageOption::Ru,
                "Lang Ru",
                "Нет подходящих действий или сочетаний клавиш.",
                "Сбросить фильтр",
            ),
        ];
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LearnLocaleFixture>());
        config.viewport = nsh_engine::Size::new(px(610.), px(800.));
        let mut app = Headless::start(config).expect("Learn locale");
        app.wait_for("id:learn.keys")?;
        app.press("id:learn.keys")?;
        app.wait_for("id:learn.filter")?;
        for (lang, button, no_match, clear_filter) in expected {
            app.press(button)?;
            app.wait_for("id:learn.filter")?;

            let action = crate::i18n::startup_message(lang, "workbench.commands");
            app.clear("id:learn.filter")?;
            app.type_text("id:learn.filter", &action)?;
            app.wait_for("id:learn.action-workbench.commands")?;
            assert_eq!(
                app.screen().count("id:learn.action-editing.duplicate")?,
                0,
                "{} action-name filter should hide unrelated actions",
                lang.tag()
            );
            assert!(
                !app.screen().texts().contains(&no_match),
                "{} action-name match must not show the empty state",
                lang.tag()
            );

            app.clear("id:learn.filter")?;
            app.type_text("id:learn.filter", "mod+shift+p")?;
            app.wait_for("id:learn.action-workbench.commands")?;
            assert_eq!(
                app.screen().count("id:learn.action-editing.duplicate")?,
                0,
                "{} shortcut filter should hide unrelated actions",
                lang.tag()
            );
            assert!(
                !app.screen().texts().contains(&no_match),
                "{} shortcut match must not show the empty state",
                lang.tag()
            );

            app.clear("id:learn.filter")?;
            app.type_text("id:learn.filter", "ZQQZ")?;
            app.wait_for(no_match)?;
            app.wait_for(clear_filter)?;
            app.wait_for("id:learn.clear-filter")?;
            let settings_empty = crate::i18n::startup_message(lang, "settings.no_results");
            let keymap_empty = crate::i18n::startup_message(lang, "workbench.no_matches");
            assert_ne!(no_match, settings_empty);
            assert_ne!(no_match, keymap_empty);
            assert!(
                !app.screen().texts().contains(&settings_empty.as_str()),
                "{} keymap reference must not reuse the settings empty state",
                lang.tag()
            );
            assert!(
                !app.screen().texts().contains(&keymap_empty.as_str()),
                "{} keymap reference must not reuse the keymap page empty state",
                lang.tag()
            );

            app.press("id:learn.clear-filter")?;
            app.wait_for("id:learn.action-workbench.commands")?;
            app.wait_for_gone("id:learn.clear-filter", std::time::Duration::from_secs(1))?;
            assert!(
                !app.screen().texts().contains(&no_match),
                "{} clearing the filter should restore the keymap reference",
                lang.tag()
            );
        }
        Ok(())
    }
}
