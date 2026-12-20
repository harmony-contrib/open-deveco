//! Editable keymap with per-preset overrides. Persist first so the displayed
//! bindings never disagree with what the next launch will load.
use super::*;
use crate::{
    controls::{item_background, primary_button, secondary_button, text_field},
    i18n::{tr, tr_string},
};
use nsh_base::{button, theme};
use nsh_core::keymap::Key;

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
        let conflict = bindings_for(&prefs)
            .into_iter()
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

pub(crate) fn settings_page() -> impl IntoElement {
    let editor = Editor {
        selected: signal(0),
        draft: signal(shortcut_for(ACTIONS[0].id, &settings()).unwrap_or_default()),
        message: signal(String::new()),
    };
    let query = signal(String::new());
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
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .on_key_down(move |event: &nsh_core::KeyEvent| {
                            let m = event.modifiers;
                            if !event.repeat
                                && let Ok(mut key) = Keystroke::parse_with(&event.key, apple_keys())
                                && (m.ctrl || m.cmd || m.alt || matches!(key.key, Key::F(_)))
                            {
                                key.modifiers = m;
                                if protected(key) {
                                    return;
                                }
                                editor.draft.set(key.to_string());
                                editor.message.set(String::new());
                            }
                        })
                        .child(
                            text_field()
                                .w_full()
                                .test_id("keymap.shortcut")
                                .placeholder(tr_string("workbench.enter"))
                                .value(move || editor.draft.get())
                                .on_change(move |next: &str| {
                                    editor.draft.set(next.to_owned());
                                    editor.message.set(String::new())
                                })
                                .on_submit(move |_: &str| editor.apply()),
                        ),
                )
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
