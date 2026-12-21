//! Editable keymap with per-preset overrides. Persist first so the displayed
//! bindings never disagree with what the next launch will load.
use super::*;
use crate::{
    controls::{button, item_background, primary_button, secondary_button, text_field},
    i18n::{tr, tr_string},
};
use nsh_base::theme;
use nsh_core::{
    KeyEvent,
    keymap::{Key, shifted},
};

#[derive(Default)]
struct Recording(bool);

pub(crate) fn recording() -> bool {
    crate::projects::local::<Recording>().with(|r| r.0)
}

// Option may report the typed glyph instead of the key name. Prefer the
// platform's physical code. GPUI currently provides none, so recognize
// the US Mac Option layer when that is the only information available.
fn option_key(code: &str, glyph: &str) -> Option<char> {
    if let Some(key) = code
        .strip_prefix("Key")
        .or_else(|| code.strip_prefix("Digit"))
        && key.len() == 1
        && key.as_bytes()[0].is_ascii_alphanumeric()
    {
        return key.chars().next().map(|c| c.to_ascii_lowercase());
    }
    Some(match code {
        "Slash" => '/',
        "Minus" => '-',
        "Equal" => '=',
        "Backslash" => '\\',
        "Quote" => '\'',
        "Semicolon" => ';',
        "Comma" => ',',
        "Period" => '.',
        "BracketLeft" => '[',
        "BracketRight" => ']',
        "Backquote" => '`',
        "Space" => ' ',
        "" => {
            let c = glyph.chars().next()?;
            if glyph.len() != c.len_utf8() {
                return None;
            }
            let keys = "abcdefghijklmnopqrstuvwxyz1234567890-=[];'/.,";
            let plain = "å∫ç∂´ƒ©˙ˆ∆˚¬µ˜øπœ®ß†¨√∑≈¥Ω¡™£¢∞§¶•ªº–≠“‘…æ÷≥≤";
            let shifted = "ÅıÇÎ´Ï˝ÓˆÔÒÂ˜Ø∏Œ‰Íˇ¨◊„˛Á¸⁄€‹›ﬁﬂ‡°·‚—±”’ÚÆ¿˘¯";
            return keys
                .chars()
                .zip(plain.chars().zip(shifted.chars()))
                .find_map(|(key, (a, b))| (c == a || c == b).then_some(key));
        }
        _ => return None,
    })
}

fn recorded_stroke(event: &KeyEvent, apple: bool) -> Option<Keystroke> {
    let mut modifiers = event.modifiers;
    if event.repeat || event.is_composing || event.cancelled || modifiers.alt_graph {
        return None;
    }
    let raw: &str = &event.key;
    let key = if raw == " " {
        Key::Char(' ')
    } else if apple && modifiers.alt && (!raw.is_ascii() || raw == "Dead") {
        Key::Char(option_key(&event.code, raw)?)
    } else if let [typed] = raw.as_bytes()
        && typed.is_ascii_punctuation()
        && let Some(base) =
            ('!'..='~').find(|c| *c != char::from(*typed) && shifted(*c) == char::from(*typed))
    {
        // GPUI may clear Shift after applying it to punctuation.
        modifiers.shift = true;
        Key::Char(base)
    } else {
        Keystroke::parse_with(raw, apple).ok()?.key
    };
    (modifiers.holds_shortcut() || matches!(key, Key::F(_))).then_some(Keystroke { key, modifiers })
}

fn settings() -> KeymapSettings {
    crate::store::draft_keymap()
}
fn save(prefs: KeymapSettings) -> Result<(), String> {
    crate::store::choose_keymap(prefs);
    Ok(())
}

fn protected(stroke: Keystroke) -> bool {
    let m = stroke.modifiers;
    stroke.reserved(os()).is_some()
        || !(m.ctrl || m.cmd || m.alt || matches!(stroke.key, Key::F(_)))
        || [
            "mod+a",
            "mod+c",
            "mod+x",
            "mod+v",
            "mod+z",
            "mod+y",
            "mod+shift+z",
            "mod+shift+v",
        ]
        .iter()
        .any(|k| Keystroke::parse_with(k, apple_keys()) == Ok(stroke))
}

fn change(action: &Action, key: Option<String>) -> Result<KeymapSettings, String> {
    let mut prefs = settings();
    // Check existing bindings before the proposed override can hide a
    // conflicting default during resolution.
    let existing = bindings_for(&prefs);
    let overrides = prefs.overrides.entry(prefs.preset).or_default();
    match key {
        Some(key) => {
            if !key.is_empty() {
                let stroke = Keystroke::parse_with(&key, apple_keys())
                    .map_err(|_| nsh_core::t!("workbench.invalid"))?;
                if protected(stroke)
                    && Keystroke::parse_with(
                        action.default_key(prefs.preset, apple_keys()),
                        apple_keys(),
                    ) != Ok(stroke)
                {
                    return Err(nsh_core::t!("workbench.invalid"));
                }
            }
            overrides.insert(action.id.into(), key);
        }
        None => {
            overrides.remove(action.id);
        }
    }
    // Resetting one action may conflict with a reassigned default as well.
    for key in action.keys(&prefs, apple_keys()) {
        let stroke = Keystroke::parse_with(key, apple_keys())
            .map_err(|_| nsh_core::t!("workbench.invalid"))?;
        let conflict = existing
            .iter()
            .find(|(other, _, k)| other.id != action.id && *k == stroke)
            .map(|(other, _, _)| nsh_core::t!(other.id))
            .or_else(|| {
                plugins::catalog()
                    .commands
                    .iter()
                    .find(|cmd| Keystroke::parse_with(&cmd.keybinding, apple_keys()) == Ok(stroke))
                    .map(|cmd| cmd.localized_title(store::ui_language().tag()).to_owned())
            });
        if let Some(name) = conflict {
            return Err(format!("{}  {name}", nsh_core::t!("workbench.conflict")));
        }
    }
    Ok(prefs)
}

fn keys(action: &Action) -> String {
    action
        .keys(&settings(), apple_keys())
        .iter()
        .filter_map(|key| Keystroke::parse_with(key, apple_keys()).ok())
        .map(|k| k.label(os(), apple_keys()))
        .collect::<Vec<_>>()
        .join("   ")
}

#[derive(Clone, Copy)]
struct Editor {
    selected: Signal<usize>,
    draft: Signal<String>,
    message: Signal<String>,
}

impl Editor {
    fn select(self, index: usize) {
        self.selected.set(index);
        self.draft
            .set(shortcut_for(ACTIONS[index].id, &settings()).unwrap_or_default());
        self.message.set(String::new());
    }
    fn result(self, result: Result<(), String>) {
        match result {
            Ok(()) => self.select(self.selected.get()),
            Err(error) => self.message.set(error),
        }
    }
    fn assign(self, key: Option<String>) {
        self.result(change(&ACTIONS[self.selected.get()], key).and_then(save))
    }
    fn apply(self) {
        let draft = self.draft.get().trim().to_lowercase();
        if draft.is_empty() {
            self.message.set(nsh_core::t!("workbench.invalid"))
        } else {
            self.assign(Some(draft))
        }
    }
}

fn shortcut_field(editor: Editor) -> impl IntoElement {
    // Native inputs own printable keys (including Option) and don't bubble
    // them. Keep recording on a focusable view. Typing a shortcut by name
    // switches to the normal text input until focus leaves it.
    let recording = crate::projects::local::<Recording>();
    let typing = signal(false);
    cleanup(move || recording.set(Recording(false)));
    view().flex_1().min_w(px(0.)).child(dynamic(move || {
        if typing.get() {
            return text_field()
                .test_id("keymap.manual")
                .w_full()
                .auto_focus(true)
                .placeholder(tr_string("workbench.enter"))
                .value(move || editor.draft.get())
                .on_change(move |next: &str| {
                    editor.draft.set(next.to_owned());
                    editor.message.set(String::new());
                })
                .on_submit(move |_: &str| editor.apply())
                .on_blur(move || typing.set(false))
                .into_element();
        }
        let field = element_ref();
        view()
            .test_id("keymap.shortcut")
            // On macOS Cmd+? would open Help search after on_key_down
            // reports the stroke, taking subsequent keys from the recorder.
            .capture_keys(if apple_keys() {
                nsh_core::KeyCapture::keys([Keystroke::parse_with("cmd+shift+/", true).unwrap()])
            } else {
                nsh_core::KeyCapture::None
            })
            .accessible(true)
            .label(tr("workbench.enter"))
            .w_full()
            .h(px(30.))
            .px_2()
            .flex_row()
            .items_center()
            .rounded(|| theme().radius)
            .bg(|| theme().background)
            .border_1()
            .border_color(|| theme().input)
            .focus(|s| s.border_color(|| theme().ring))
            .element_ref(&field)
            .focusable(true)
            .on_press(move || field.focus())
            .on_focus(move || recording.set(Recording(true)))
            .on_blur(move || recording.set(Recording(false)))
            .on_key_down(move |event: &KeyEvent| {
                if let Some(key) = recorded_stroke(event, apple_keys()) {
                    if !protected(key) {
                        editor.draft.set(key.to_string());
                        editor.message.set(String::new());
                    }
                } else if !event.repeat
                    && !event.is_composing
                    && !event.cancelled
                    && !event.modifiers.holds_shortcut()
                    && !event.modifiers.alt_graph
                {
                    let raw: &str = &event.key;
                    if raw == "Enter" {
                        editor.apply();
                    } else if raw == "Backspace" || raw == "Delete" {
                        editor.draft.set(String::new());
                        editor.message.set(String::new());
                    } else if raw.len() == 1 && raw.as_bytes()[0].is_ascii_graphic() {
                        editor.draft.set(raw.to_owned());
                        editor.message.set(String::new());
                        recording.set(Recording(false));
                        typing.set(true);
                    }
                }
            })
            .child(
                text(move || {
                    let draft = editor.draft.get();
                    if draft.is_empty() {
                        tr("workbench.enter")()
                    } else {
                        draft.into()
                    }
                })
                .flex_1()
                .truncate()
                .text_size(px(13.))
                .text_color(move || {
                    if editor.draft.with(String::is_empty) {
                        theme().muted_foreground
                    } else {
                        theme().foreground
                    }
                }),
            )
            .into_element()
    }))
}

#[derive(Default, Clone)]
struct RequestedAction(Option<usize>);

pub(crate) fn assign_shortcut(index: usize) {
    crate::projects::local::<RequestedAction>().set(RequestedAction(Some(index)));
    store::select_settings_page(SettingsPage::Keymap);
}

pub(crate) fn settings_page() -> impl IntoElement {
    let mut requested = None;
    crate::projects::local::<RequestedAction>().update(|action| requested = action.0.take());
    let index = requested.unwrap_or_default();
    let editor = Editor {
        selected: signal(index),
        draft: signal(shortcut_for(ACTIONS[index].id, &settings()).unwrap_or_default()),
        message: signal(String::new()),
    };
    let query = signal(
        requested
            .map(|i| nsh_core::t!(ACTIONS[i].id))
            .unwrap_or_default(),
    );
    let preset = move |value, label| {
        let selected = move || settings().preset == value;
        secondary_button(tr(label), move || {
            let mut prefs = settings();
            prefs.preset = value;
            editor.result(save(prefs));
        })
        .selected(selected)
        .border_color(move || {
            if selected() {
                theme().ring
            } else {
                theme().border
            }
        })
    };
    view()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .px_4()
        .py_2()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(preset(KeymapPreset::DevEco, "workbench.deveco"))
                .child(preset(KeymapPreset::VsCode, "workbench.vscode"))
                .child(view().flex_1())
                .child(secondary_button(tr("workbench.restore"), move || {
                    let mut prefs = settings();
                    prefs.overrides.remove(&prefs.preset);
                    editor.result(save(prefs));
                })),
        )
        .child(
            text_field()
                .w_full()
                .test_id("keymap.filter")
                .placeholder(tr_string("workbench.filter"))
                .value(move || query.get())
                .on_change(move |next: &str| query.set(next.to_owned())),
        )
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .border_1()
                .border_color(|| theme().border)
                .child(dynamic(move || {
                    let q = query.get().trim().to_lowercase();
                    let mut rows = Vec::new();
                    let mut last = "";
                    for (index, action) in ACTIONS.iter().enumerate() {
                        let shortcuts = keys(action);
                        let label = nsh_core::t!(action.id);
                        let group = nsh_core::t!(action.group);
                        if !q.is_empty()
                            && !format!(
                                "{group} {label} {shortcuts} {} {}",
                                action.id,
                                action.keys(&settings(), apple_keys()).join(" ")
                            )
                            .to_lowercase()
                            .contains(&q)
                        {
                            continue;
                        }
                        if action.group != last {
                            last = action.group;
                            rows.push(
                                view()
                                    .w_full()
                                    .px_2()
                                    .py_1()
                                    .bg(|| theme().sidebar)
                                    .child(
                                        text(SharedString::from(group))
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::SEMIBOLD),
                                    )
                                    .into_element(),
                            );
                        }
                        let selected = move || editor.selected.get() == index;
                        let color = move || {
                            if selected() {
                                theme().sidebar_primary_foreground
                            } else {
                                theme().foreground
                            }
                        };
                        rows.push(
                            button()
                                .w_full()
                                .px_3()
                                .h(px(27.))
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .selected(selected)
                                .bg(move || item_background(selected(), false))
                                .hover(move |s| s.bg(move || item_background(selected(), true)))
                                .on_press(move || editor.select(index))
                                .child(
                                    text(SharedString::from(label))
                                        .text_size(px(13.))
                                        .text_color(color)
                                        .flex_1()
                                        .truncate(),
                                )
                                .child(
                                    text(SharedString::from(shortcuts))
                                        .text_size(px(12.))
                                        .text_color(color),
                                )
                                .into_element(),
                        );
                    }
                    if rows.is_empty() {
                        rows.push(text(tr("plugins.no_matches")).m_2().into_element());
                    }
                    rows
                })),
        )
        .child(
            text(move || SharedString::from(nsh_core::t!(ACTIONS[editor.selected.get()].id)))
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            view()
                .flex_row()
                .gap_1()
                .items_center()
                .child(shortcut_field(editor))
                .child(primary_button(tr("workbench.assign"), move || {
                    editor.apply()
                }))
                .child(secondary_button(tr("workbench.remove"), move || {
                    editor.assign(Some(String::new()))
                }))
                .child(secondary_button(tr("workbench.reset"), move || {
                    editor.assign(None)
                })),
        )
        .child(
            text(move || SharedString::from(editor.message.get()))
                .text_size(px(12.))
                .text_color(|| theme().destructive),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorder_normalizes_typed_glyphs_with_and_without_physical_keys() {
        for (key, code, expected) in [
            (" ", "", "ctrl+space"),
            ("?", "", "cmd+shift+/"),
            ("+", "Equal", "cmd+shift+="),
            ("+", "", "cmd+shift+="),
            (">", "", "cmd+shift+."),
            ("O", "", "cmd+o"),
            ("ø", "", "alt+o"),
            ("Ø", "KeyO", "shift+alt+o"),
            ("∂", "KeyO", "alt+o"),
            ("÷", "Slash", "alt+/"),
            ("ArrowDown", "", "alt+down"),
            ("F11", "", "f11"),
        ] {
            let expected = Keystroke::parse_with(expected, true).unwrap();
            let mut event = KeyEvent::default();
            event.key = key.into();
            event.code = code.into();
            event.modifiers = expected.modifiers;
            if matches!(key, "?" | "+" | ">") {
                event.modifiers.shift = false;
            }
            assert_eq!(recorded_stroke(&event, true), Some(expected), "{key}");
            event.modifiers.alt_graph = true;
            assert_eq!(recorded_stroke(&event, true), None);
            event.modifiers.alt_graph = false;
            event.repeat = true;
            assert_eq!(recorded_stroke(&event, true), None);
        }
    }

    #[component]
    fn RecorderHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        let editor = Editor {
            selected: signal(0),
            draft: signal(String::new()),
            message: signal(String::new()),
        };
        view()
            .size_full()
            .flex_col()
            .child(shortcut_field(editor))
            .child(text(move || {
                format!("Recording {} [{}]", recording(), editor.draft.get())
            }))
            .child(text_field().test_id("keymap.other"))
    }

    #[test]
    fn recorder_replaces_draft_without_typing_into_a_native_field() -> Result<(), String> {
        // NSH headless dispatches raw key events on its simulated Linux desktop.
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RecorderHarness>());
        config.environment.os = nsh_core::platform::Os::Linux;
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:keymap.shortcut")?;
        app.press("id:keymap.shortcut")?;
        app.wait_for("Recording true []")?;
        for (key, expected) in [
            ("ctrl+space", "ctrl+space"),
            ("ctrl+shift+/", "ctrl+shift+/"),
            ("cmd+shift+/", "shift+cmd+/"),
            ("cmd+shift+=", "shift+cmd+="),
            ("cmd+shift+.", "shift+cmd+."),
            ("alt+o", "alt+o"),
            ("ctrl+s", "ctrl+s"),
        ] {
            app.press_key(key)?;
            app.wait_for(&format!("Recording true [{expected}]"))?;
        }
        app.press_key("tab")?;
        app.wait_for("Recording false [ctrl+s]")
    }

    #[component]
    fn BindingHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::workbench::bind(false);
        let action = ACTIONS.iter().find(|a| a.id == "workbench.left").unwrap();
        assert!(
            change(action, Some("mod+s".into()))
                .unwrap_err()
                .contains("Save File")
        );
        assert!(
            change(action, Some("shift+f12".into()))
                .unwrap_err()
                .contains("Restore")
        );
        assert!(change(action, Some("mod+x".into())).is_err());
        assert!(change(action, Some("z".into())).is_err());
        let visible = LeftToolTab::Project.visible();
        view()
            .size_full()
            .flex_col()
            .child(text(move || {
                format!("Changed {}", LeftToolTab::Project.visible() != visible)
            }))
            .child(
                button()
                    .on_press(move || {
                        let next = change(action, Some("ctrl+shift+u".into())).unwrap();
                        global::<Preferences>().set(Preferences(next));
                    })
                    .child(text("Assign")),
            )
            .child(
                button()
                    .on_press(move || {
                        let mut next = settings();
                        next.preset = KeymapPreset::VsCode;
                        global::<Preferences>().set(Preferences(next));
                    })
                    .child(text("Switch")),
            )
    }

    #[test]
    fn keymap_rejects_conflicts_and_releases_replaced_bindings() -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<BindingHarness>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Changed false")?;
        app.press("Assign")?;
        app.press_key("ctrl+shift+u")?;
        app.wait_for("Changed true")?;
        app.press("Switch")?;
        app.press_key("ctrl+shift+u")?;
        app.wait_for("Changed true")?;
        app.press_key("mod+b")?;
        app.wait_for("Changed false")
    }
}
