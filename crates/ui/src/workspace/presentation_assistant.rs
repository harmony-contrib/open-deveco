//! Floating bottom HUD overlay for Presentation Assistant.
//!
//! Displays the localized name and effective shortcut for explicitly invoked
//! workbench and menu actions while Presentation Assistant is enabled, without
//! capturing raw text/password input or intercepting focus/pointer events.

use std::time::Duration;

use nsh_base::theme;
use nsh_core::{LineHeight, prelude::*};

use crate::{
    i18n::tr_string,
    store::{self, AppScreen},
};

const DEFAULT_DISPLAY_DURATION: Duration = Duration::from_millis(3200);

#[derive(Clone, PartialEq, Eq)]
struct HudEntry {
    label_key: &'static str,
    shortcut_id: &'static str,
    serial: u64,
}

#[derive(Clone, Default)]
struct HudState {
    entry: Option<HudEntry>,
    serial: u64,
    #[cfg(test)]
    timeout_override: Option<Duration>,
}

fn hud_signal() -> Signal<HudState> {
    crate::projects::local::<HudState>()
}

/// Record an executed IDE action or menu command by stable locale/action key.
/// Never pass raw keystrokes or typed text into this function.
pub(crate) fn record_action(id: &'static str) {
    if !store::presentation_assistant_enabled() || store::current_screen() != AppScreen::Workspace {
        return;
    }
    hud_signal().update(|state| {
        state.serial = state.serial.wrapping_add(1);
        state.entry = Some(HudEntry {
            label_key: id,
            shortcut_id: id,
            serial: state.serial,
        });
    });
}

/// Immediately clear any visible Presentation Assistant HUD entry.
pub(crate) fn clear() {
    let hud = hud_signal();
    if hud.with_untracked(|state| state.entry.is_some()) {
        hud.update(|state| {
            state.entry = None;
        });
    }
}

#[cfg(test)]
pub(crate) fn set_display_duration_for_test(duration: Option<Duration>) {
    hud_signal().update(|state| {
        state.timeout_override = duration;
    });
}

pub(crate) fn overlay() -> impl IntoElement {
    let hud = hud_signal();
    cleanup(clear);
    effect(move || {
        if !store::presentation_assistant_enabled()
            || store::current_screen() != AppScreen::Workspace
        {
            untracked(clear);
            return;
        }
        let (serial, duration) = hud.with(|state| {
            #[cfg(test)]
            let duration = state.timeout_override.unwrap_or(DEFAULT_DISPLAY_DURATION);
            #[cfg(not(test))]
            let duration = DEFAULT_DISPLAY_DURATION;
            (state.entry.as_ref().map(|entry| entry.serial), duration)
        });
        if let Some(serial) = serial {
            let timer = set_timeout(duration, move || {
                hud.update(|state| {
                    if state
                        .entry
                        .as_ref()
                        .is_some_and(|current| current.serial == serial)
                    {
                        state.entry = None;
                    }
                });
            });
            cleanup(move || timer.cancel());
        }
    });

    let visible_entry = move || {
        if !store::presentation_assistant_enabled()
            || store::current_screen() != AppScreen::Workspace
        {
            return None;
        }
        hud.with(|state| state.entry.clone())
    };
    let visible_shortcut = move || {
        let id = visible_entry()?.shortcut_id;
        crate::workbench::shortcut_display(id)
    };

    when(
        move || visible_entry().is_some(),
        move || {
            view()
                .pointer_events(PointerEvents::None)
                .absolute()
                .left(px(0.))
                .right(px(0.))
                .bottom(px(44.))
                .z_index(220)
                .flex_row()
                .justify_center()
                .px_4()
                .child(
                    view()
                        .test_id("presentation-assistant-hud")
                        .pointer_events(PointerEvents::None)
                        .max_w(px(560.))
                        .px_3()
                        .py_2()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .rounded(px(8.))
                        .shadow_lg()
                        .border_1()
                        .border_color(|| theme().border)
                        .bg(|| theme().popover)
                        .text_color(|| theme().popover_foreground)
                        .child(
                            text(move || {
                                visible_entry()
                                    .map(|entry| tr_string(entry.label_key)())
                                    .unwrap_or_default()
                            })
                            .test_id("presentation-assistant-action")
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(13.))
                            .line_height(LineHeight::Normal)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(|| theme().popover_foreground),
                        )
                        .child(when(
                            move || visible_shortcut().is_some(),
                            move || {
                                view()
                                    .test_id("presentation-assistant-shortcut")
                                    .pointer_events(PointerEvents::None)
                                    .h(px(22.))
                                    .px_2()
                                    .flex_row()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .rounded(px(4.))
                                    .bg(|| theme().muted)
                                    .border_1()
                                    .border_color(|| theme().border)
                                    .child(
                                        text(move || visible_shortcut().unwrap_or_default())
                                            .text_size(px(12.))
                                            .line_height(LineHeight::Normal)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(|| theme().foreground),
                                    )
                            },
                        )),
                )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LanguageOption;
    use nsh_core::platform::Os;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{KeymapPreset, KeymapSettings};

    #[component]
    fn PresentationAssistantHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        store::seed_plugin_editor();
        store::set_ui_language(LanguageOption::En);
        let secret = signal(String::new());
        let probe =
            |key: &'static str, value: fn() -> String| text(move || format!("{key}={}", value()));

        view()
            .relative()
            .size_full()
            .flex_col()
            .child(crate::theme::display::attach())
            .child(
                when(
                    || store::current_screen() == AppScreen::Workspace,
                    crate::workspace::workspace_shell,
                )
                .otherwise(|| text("screen=Welcome")),
            )
            .child(crate::plugins::plugin_window())
            .child(crate::controls::floating_context_menu_layer())
            .child(
                view()
                    .absolute()
                    .left(px(4.))
                    .bottom(px(4.))
                    .flex_col()
                    .gap_1()
                    .child(probe("pa", || {
                        store::presentation_assistant_enabled().to_string()
                    }))
                    .child(probe("pref_pa", || {
                        store::preferences().presentation_assistant.to_string()
                    }))
                    .child(probe("pm", || {
                        store::presentation_mode_active().to_string()
                    }))
                    .child(probe("content", || {
                        store::active_content().replace('\n', "|")
                    }))
                    .child(text(move || {
                        format!("secret_len={}", secret.with(String::len))
                    }))
                    .child(
                        crate::controls::text_field()
                            .test_id("pa-secret-input")
                            .label("Secret")
                            .w(px(160.))
                            .masked(true)
                            .value(move || secret.get())
                            .on_change(move |value: &str| secret.set(value.to_owned())),
                    )
                    .child(
                        crate::controls::secondary_button("Back Welcome", store::back_to_welcome)
                            .test_id("pa-back-welcome"),
                    )
                    .child(
                        crate::controls::secondary_button("Theme Dark", || {
                            nsh_core::element::set_color_scheme(crate::Appearance::Dark);
                        })
                        .test_id("pa-theme-dark"),
                    )
                    .child(
                        crate::controls::secondary_button("Theme Light", || {
                            nsh_core::element::set_color_scheme(crate::Appearance::Light);
                        })
                        .test_id("pa-theme-light"),
                    )
                    .child(
                        crate::controls::secondary_button("Lang ZhCn", || {
                            store::set_ui_language(LanguageOption::ZhCn);
                        })
                        .test_id("pa-lang-zh-cn"),
                    )
                    .child(
                        crate::controls::secondary_button("Lang ZhTw", || {
                            store::set_ui_language(LanguageOption::ZhTw);
                        })
                        .test_id("pa-lang-zh-tw"),
                    )
                    .child(
                        crate::controls::secondary_button("Lang Ru", || {
                            store::set_ui_language(LanguageOption::Ru);
                        })
                        .test_id("pa-lang-ru"),
                    )
                    .child(
                        crate::controls::secondary_button("Lang En", || {
                            store::set_ui_language(LanguageOption::En);
                        })
                        .test_id("pa-lang-en"),
                    )
                    .child(
                        crate::controls::secondary_button("Bind Assistant Shortcut", || {
                            let mut keymap = KeymapSettings::default();
                            keymap
                                .overrides
                                .entry(KeymapPreset::DevEco)
                                .or_default()
                                .insert(
                                    "appearance.presentation_assistant".into(),
                                    "ctrl+alt+p".into(),
                                );
                            crate::workbench::apply_keymap(keymap);
                        })
                        .test_id("pa-bind-shortcut"),
                    )
                    .child(
                        crate::controls::secondary_button("Override Save And VsCode", || {
                            let mut keymap = KeymapSettings {
                                preset: KeymapPreset::VsCode,
                                ..Default::default()
                            };
                            keymap
                                .overrides
                                .entry(KeymapPreset::VsCode)
                                .or_default()
                                .insert("menu.save_file".into(), "ctrl+alt+k".into());
                            crate::workbench::apply_keymap(keymap);
                        })
                        .test_id("pa-override-keymap"),
                    )
                    .child(
                        crate::controls::secondary_button("Focus Editor", || {
                            crate::plugins::EditorTarget::active().focus_source();
                        })
                        .test_id("pa-focus-editor"),
                    )
                    .child(
                        crate::controls::secondary_button("Fast Timeout", || {
                            set_display_duration_for_test(Some(Duration::from_millis(250)));
                        })
                        .test_id("pa-fast-timeout"),
                    )
                    .child(
                        crate::controls::secondary_button("Normal Timeout", || {
                            set_display_duration_for_test(None);
                        })
                        .test_id("pa-normal-timeout"),
                    ),
            )
    }

    fn toggle_from_appearance_menu(app: &mut Headless) -> Result<(), String> {
        app.press("Main Menu")?;
        app.press("View")?;
        app.press("Appearance")?;
        app.press("Presentation Assistant")
    }

    #[test]
    fn presentation_assistant_shows_actions_live_shortcuts_find_action_locales_and_omits_unbound()
    -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<PresentationAssistantHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1280.), px(800.));
        let mut app = Headless::start(config).expect("presentation assistant harness");

        app.wait_for("pa=false")?;
        app.wait_for("pref_pa=false")?;
        assert!(
            app.screen()
                .layout("id:presentation-assistant-hud")?
                .is_none(),
            "HUD must stay hidden when Presentation Assistant is disabled"
        );

        // Disabled state never surfaces HUD for shortcuts or Find Action.
        app.press_key("ctrl+alt+shift+p")?;
        app.wait_for("pm=true")?;
        assert!(
            app.screen()
                .layout("id:presentation-assistant-hud")?
                .is_none()
        );
        app.press_key("ctrl+alt+shift+p")?;
        app.wait_for("pm=false")?;

        // Enable independently from View -> Appearance -> Presentation Assistant.
        toggle_from_appearance_menu(&mut app)?;
        app.wait_for("pa=true")?;
        app.wait_for("pref_pa=true")?;
        app.wait_for("pm=false")?;
        app.wait_for("id:presentation-assistant-hud")?;
        app.wait_for("Toggle Presentation Assistant")?;
        assert!(
            app.screen()
                .layout("id:presentation-assistant-shortcut")?
                .is_none(),
            "unbound actions must omit shortcut badge without empty brackets"
        );

        // Invoke a bound keyboard shortcut and confirm action name + live shortcut.
        app.press_key("ctrl+alt+shift+p")?;
        app.wait_for("pm=true")?;
        app.wait_for("id:presentation-assistant-hud >> text:Toggle Presentation Mode")?;
        app.wait_for("id:presentation-assistant-shortcut >> text:Ctrl+Alt+Shift+P")?;
        app.press_key("ctrl+alt+shift+p")?;
        app.wait_for("pm=false")?;

        // Assign a custom shortcut to Presentation Assistant, re-toggle via shortcut, and verify badge.
        app.press("id:pa-bind-shortcut")?;
        app.wait_for("id:presentation-assistant-hud")?;
        app.press_key("ctrl+alt+p")?;
        app.wait_for("pa=false")?;
        app.wait_for_gone("id:presentation-assistant-hud", Duration::from_secs(1))?;
        app.press_key("ctrl+alt+p")?;
        app.wait_for("pa=true")?;
        app.wait_for("id:presentation-assistant-hud >> text:Toggle Presentation Assistant")?;
        app.wait_for("id:presentation-assistant-shortcut >> text:Ctrl+Alt+P")?;

        // Switch keymap preset to VsCode & override Save File; confirm real shortcut shows.
        app.press("id:pa-override-keymap")?;
        app.press_key("ctrl+alt+k")?;
        app.wait_for("id:presentation-assistant-hud >> text:Save File")?;
        app.wait_for("id:presentation-assistant-shortcut >> text:Ctrl+Alt+K")?;

        // Preset default without override (`workbench.definition` is F12 in VsCode).
        app.press_key("f12")?;
        app.wait_for("id:presentation-assistant-hud >> text:Go to Declaration or Usages")?;
        app.wait_for("id:presentation-assistant-shortcut >> text:F12")?;

        // Open Command Palette / Find Action via keyboard, verify typing query does not appear in HUD, and Escape cancels.
        app.press_key("ctrl+shift+p")?;
        app.wait_for("id:workbench.query")?;
        app.wait_for("id:presentation-assistant-hud >> text:Command Palette")?;
        app.type_text("id:workbench.query", "HiddenQueryText")?;
        app.wait_for("id:presentation-assistant-hud >> text:Command Palette")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:workbench.query", Duration::from_secs(1))?;
        assert!(app.screen().layout("text:HiddenQueryText")?.is_none());

        // Trigger Save File again and verify all 4 locales and Light/Dark themes keep valid centered bounds.
        app.press_key("ctrl+alt+k")?;
        app.wait_for("id:presentation-assistant-hud >> text:Save File")?;
        app.press("id:pa-theme-dark")?;
        for (button, expected) in [
            ("id:pa-lang-zh-cn", "保存当前文件"),
            ("id:pa-lang-zh-tw", "儲存目前檔案"),
            ("id:pa-lang-ru", "Сохранить файл"),
            ("id:pa-lang-en", "Save File"),
        ] {
            app.press(button)?;
            app.wait_for(expected)?;
            let bounds = app
                .screen()
                .layout("id:presentation-assistant-hud")?
                .expect("HUD visible across themes and locales")
                .bounds;
            assert!(bounds.size.width > px(40.));
            assert!(bounds.bottom() <= px(800.));
        }
        app.press("id:pa-theme-light")?;
        app.wait_for("Save File")?;
        Ok(())
    }

    #[test]
    fn presentation_assistant_ignores_editor_and_masked_inputs_preserves_focus_and_auto_clears()
    -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<PresentationAssistantHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1280.), px(800.));
        let mut app = Headless::start(config).expect("presentation assistant privacy harness");

        app.wait_for("pa=false")?;

        // Verify bounded auto-dismiss hides the HUD after expiry.
        app.press("id:pa-fast-timeout")?;
        toggle_from_appearance_menu(&mut app)?;
        app.wait_for("pa=true")?;
        app.wait_for("id:presentation-assistant-hud")?;
        app.wait_for_gone("id:presentation-assistant-hud", Duration::from_secs(2))?;
        app.press("id:pa-normal-timeout")?;

        // Typing ordinary text in the source editor never triggers HUD or loses focus.
        app.press("id:pa-focus-editor")?;
        app.press_key("x")?;
        app.press_key("y")?;
        app.press_key("z")?;
        app.wait_for("text:/content=.*xyz/")?;
        assert!(
            app.screen()
                .layout("id:presentation-assistant-hud")?
                .is_none(),
            "ordinary typing in the editor must not trigger Presentation Assistant HUD"
        );

        // Typing in a masked/password field never surfaces secret text and shows no HUD.
        app.type_text("id:pa-secret-input", "SuperSecretPassword!987")?;
        app.wait_for("secret_len=23")?;
        assert!(
            app.screen()
                .layout("id:presentation-assistant-hud")?
                .is_none(),
            "masked input must never appear in Presentation Assistant HUD"
        );

        // HUD stays non-focus-stealing while active and disappears immediately when toggled off.
        app.press_key("ctrl+alt+shift+p")?;
        app.wait_for("pm=true")?;
        app.wait_for("id:presentation-assistant-hud >> text:Toggle Presentation Mode")?;
        app.press("id:pa-focus-editor")?;
        app.press_key("w")?;
        app.wait_for("text:/content=.*w/")?;
        app.wait_for("id:presentation-assistant-hud")?;
        app.press_key("ctrl+alt+shift+p")?;
        app.wait_for("pm=false")?;
        toggle_from_appearance_menu(&mut app)?;
        app.wait_for("pa=false")?;
        app.wait_for_gone("id:presentation-assistant-hud", Duration::from_secs(1))?;
        app.press("id:pa-focus-editor")?;
        app.press_key("q")?;
        app.wait_for("text:/content=.*q/")?;
        assert!(
            app.screen()
                .layout("id:presentation-assistant-hud")?
                .is_none()
        );

        // Leaving workspace immediately clears HUD even before expiry.
        toggle_from_appearance_menu(&mut app)?;
        app.wait_for("pa=true")?;
        app.wait_for("id:presentation-assistant-hud")?;
        app.press("id:pa-back-welcome")?;
        app.wait_for("screen=Welcome")?;
        app.wait_for_gone("id:presentation-assistant-hud", Duration::from_secs(1))?;
        Ok(())
    }
}
