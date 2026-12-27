//! Contextual source-editor key bindings and first-open folding defaults.
use crate::{plugins::EditorTarget, store};
use nsh_base::editor::{EditorCommand, EditorPosition, EditorSelection};
use nsh_core::prelude::*;
use open_deveco_core::model::{FoldingOptions, SmartKeys};

fn register(key: &'static str, run: impl Fn() + 'static) {
    nsh_core::element::on_key_with(
        key,
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            over_focused: nsh_core::keymap::OverFocused::Always,
            ..Default::default()
        },
        move |_| run(),
    );
}

#[derive(Debug, PartialEq)]
enum Action {
    Skip,
    Comment(String, EditorPosition),
}

fn action(text: &str, pos: EditorPosition, key: &str, settings: SmartKeys) -> Option<Action> {
    let line = text.split('\n').nth(pos.line as usize)?;
    let mut chars = line.chars();
    let mut units = pos.column;
    while units > 0 {
        units = units.checked_sub(chars.next()?.len_utf16() as u32)?;
    }
    let after = chars.as_str();
    if key == "tab" && settings.tab_out && after.starts_with([')', ']', '}', '\'', '"', '`']) {
        return Some(Action::Skip);
    }
    if key != "enter" || !after.trim().is_empty() {
        return None;
    }
    let before = &line[..line.len() - after.len()];
    let marker = before.trim_start();
    let doc = marker == "/**" && settings.documentation_stub;
    if !(doc || settings.close_comment && matches!(marker, "/*" | "/**")) {
        return None;
    }
    let indent = &before[..before.len() - marker.len()];
    let first = if doc { " * " } else { " " };
    let mut end = pos;
    let mut insert = format!("\n{indent}{first}");
    super::advance(&mut end, &insert);
    let tail = text
        .split('\n')
        .skip(pos.line as usize + 1)
        .find(|line| !line.trim().is_empty());
    if tail.is_none_or(|line| !line.trim_start().starts_with('*')) {
        insert.push_str(&format!("\n{indent} */"));
    }
    Some(Action::Comment(insert, end))
}

fn extra(target: EditorTarget, key: &str, options: SmartKeys) -> Option<Action> {
    if !((key == "tab" && options.tab_out)
        || (key == "enter" && (options.close_comment || options.documentation_stub)))
    {
        return None;
    }
    let (_, api) = target.api()?;
    let selections = api.selections();
    let [selection] = selections.as_slice() else {
        return None;
    };
    if selection.anchor != selection.head {
        return None;
    }
    let text = store::format::display(store::pane_content(target.split()));
    action(&text, selection.head, key, options)
}

pub(super) fn bind(target: EditorTarget, focused: Signal<bool>) -> Signal<u64> {
    let revision = signal(0u64);
    let settings = computed(|| store::editor_pref(|p| p.editor_options.smart_keys));
    effect(move || {
        if !focused.get() || target.locked() || crate::modals::is_open() {
            return;
        }
        let _ = revision.get();
        let options = settings.get();
        for key in ["tab", "enter", "space"] {
            if super::templates::ready(target, key)
                || (key == "tab" && super::templates::has_session(target))
                || extra(target, key, options).is_some()
            {
                register(key, move || {
                    if !focused.get_untracked() || target.locked() || crate::modals::is_open() {
                        return;
                    }
                    if key == "tab" && super::templates::advance_tabstop(target) {
                        return;
                    }
                    if super::templates::expand(target, key) {
                        return;
                    }
                    let Some((_, api)) = target.api() else {
                        return;
                    };
                    match extra(target, key, options) {
                        Some(Action::Skip) => api.run(EditorCommand::MoveRight),
                        Some(Action::Comment(insert, end)) => {
                            api.insert(insert);
                            api.set_selections(vec![EditorSelection::caret(end)]);
                        }
                        None => match key {
                            "tab" => api.run(EditorCommand::Indent),
                            "enter" => api.run(EditorCommand::Newline),
                            _ => api.insert(" ".to_owned()),
                        },
                    }
                });
            }
        }
        if super::templates::has_session(target) {
            register("shift+tab", move || {
                if focused.get_untracked() && !target.locked() && !crate::modals::is_open() {
                    super::templates::retreat_tabstop(target);
                }
            });
            register("escape", move || {
                if focused.get_untracked() && !target.locked() && !crate::modals::is_open() {
                    super::templates::cancel_tabstop(target);
                }
            });
            if super::templates::active_has_choices(target) {
                register("alt+]", move || {
                    if focused.get_untracked() && !target.locked() && !crate::modals::is_open() {
                        super::templates::cycle_choice(target, true);
                    }
                });
                register("alt+[", move || {
                    if focused.get_untracked() && !target.locked() && !crate::modals::is_open() {
                        super::templates::cycle_choice(target, false);
                    }
                });
            }
        }
        // NSH has one switch for both quote and bracket pairing. Keep its
        // language-aware behavior, bypassing only disabled families.
        if !(options.paired_quotes || options.paired_brackets) {
            return;
        }
        let replace_selection = !options.surround_selection
            && target
                .api()
                .is_some_and(|(_, api)| api.selections().iter().any(|s| s.head != s.anchor));
        for (key, literal, quote) in [
            ("shift+9", "(", false),
            ("[", "[", false),
            ("shift+[", "{", false),
            ("'", "'", true),
            ("shift+'", "\"", true),
            ("`", "`", true),
        ] {
            let pair = if quote {
                options.paired_quotes
            } else {
                options.paired_brackets
            };
            if replace_selection || !pair {
                register(key, move || {
                    if focused.get_untracked()
                        && !target.locked()
                        && !crate::modals::is_open()
                        && let Some((_, api)) = target.api()
                    {
                        api.insert(literal.to_owned());
                    }
                });
            }
        }
    });
    revision
}

fn collapse(options: FoldingOptions, kind: &str) -> bool {
    options.enabled
        && match kind {
            "header" => options.file_header,
            "imports" => options.imports,
            "documentation" => options.comments,
            "method" => options.methods,
            "region" => options.regions,
            _ => false,
        }
}

pub(super) fn fold_defaults(target: EditorTarget) {
    let split = target.split();
    let settings = computed(|| store::editor_pref(|p| p.editor_options.folding));
    // Once per mounted document. Re-analysis while typing must not undo a
    // manual unfold. Never fold another file on a delayed frame.
    let applied = std::cell::Cell::new(false);
    let alive = signal(());
    effect(move || {
        if applied.get() {
            return;
        }
        let prefs = settings.get();
        if !prefs.enabled
            || !(prefs.file_header
                || prefs.imports
                || prefs.comments
                || prefs.methods
                || prefs.regions)
        {
            return;
        }
        let ranges = store::pane_folds(split);
        if ranges.is_empty() {
            return;
        }
        let path = store::pane_path(split);
        applied.set(true);
        crate::projects::after_render(move || {
            if alive.try_get().is_none()
                || store::pane_path(split) != path
                || settings.get() != prefs
            {
                return;
            }
            if let Some((_, api)) = target.api() {
                for range in ranges.into_iter().rev() {
                    if range
                        .kind
                        .as_deref()
                        .is_some_and(|kind| collapse(prefs, kind))
                    {
                        api.fold(range.start_line);
                    }
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[component]
    fn KeyFixture() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor_arkts("()\n/**");
        store::seed_smart_keys(SmartKeys {
            tab_out: true,
            documentation_stub: true,
            paired_quotes: false,
            ..Default::default()
        });
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| format!("Caret {:?}", store::editor_cursor_pos())))
            .child(text(|| {
                format!("Buffer {:?}", store::active_content().as_str())
            }))
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn smart_actions_use_the_source_caret_and_a_single_comment_edit() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<KeyFixture>());
        config.environment.os = nsh_core::platform::Os::Linux;
        let mut app = nsh_testing::Headless::start(config).expect("smart keys");
        app.wait_for("id:workspace-editor")?;
        app.press("id:editor-tab-0")?;
        app.press_key("right")?;
        app.wait_for("Caret (1, 2)")?;
        app.press_key("tab")?;
        app.wait_for("Caret (1, 3)")?;
        app.press_key("down")?;
        app.press_key("end")?;
        app.wait_for("Caret (2, 4)")?;
        app.press_key("enter")?;
        app.wait_for(r#"Buffer "()\n/**\n * \n */""#)?;
        app.press_key("ctrl+z")?;
        app.wait_for(r#"Buffer "()\n/**""#)
    }

    #[test]
    fn smart_actions_preserve_utf16_selection_and_comment_indent() {
        let settings = SmartKeys {
            tab_out: true,
            documentation_stub: true,
            ..Default::default()
        };
        let caret = EditorPosition::new(0, 3);
        assert_eq!(action("(🦀)", caret, "tab", settings), Some(Action::Skip));
        assert_eq!(
            action("(🦀)", EditorPosition::new(0, 2), "tab", settings),
            None
        );
        assert_eq!(action("(🦀)", caret, "tab", SmartKeys::default()), None);
        let comment = EditorPosition::new(1, 5);
        assert_eq!(
            action("let a=1;\n  /**", comment, "enter", settings),
            Some(Action::Comment(
                "\n   * \n   */".into(),
                EditorPosition::new(2, 5)
            ))
        );
        assert_eq!(
            action("let a=1;\n  /**\n   */", comment, "enter", settings),
            Some(Action::Comment("\n   * ".into(), EditorPosition::new(2, 5)))
        );
        assert_eq!(
            action("let a=1;\n  /**text", comment, "enter", settings),
            None
        );
    }
}
