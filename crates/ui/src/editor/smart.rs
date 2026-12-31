//! Contextual source-editor key bindings and first-open folding defaults.
use crate::{plugins::EditorTarget, store};
use nsh_base::editor::{EditorCommand, EditorEdit, EditorPosition, EditorRange, EditorSelection};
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

fn utf16_len(text: &str) -> u32 {
    text.encode_utf16().count() as u32
}

fn visual_column(text: &str, tab_width: usize) -> usize {
    let tab = tab_width.max(1);
    text.chars().fold(0, |column, ch| {
        if ch == '\t' {
            column + tab - column % tab
        } else {
            column + 1
        }
    })
}

fn indent_unit(indent_width: u32, tab_width: u32, spaces: bool) -> String {
    let indent = indent_width.max(1) as usize;
    if spaces {
        return " ".repeat(indent);
    }
    let tab = tab_width.max(1) as usize;
    format!("{}{}", "\t".repeat(indent / tab), " ".repeat(indent % tab))
}

fn open_tag_at_end(code: &str) -> Option<&str> {
    let tag_end = code.strip_suffix('>')?;
    if tag_end.ends_with(['=', '-', '/']) {
        return None;
    }
    let at = tag_end.rfind('<')?;
    if tag_end[..at].ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.')) {
        return None;
    }
    let inner = &tag_end[at + 1..];
    if inner.starts_with(['/', '?', '!']) {
        return None;
    }
    let name_len = inner
        .find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | ':' | '.' | '_')))
        .unwrap_or(inner.len());
    let name = &inner[..name_len];
    let rest = &inner[name_len..];
    if rest.is_empty() || (!name.is_empty() && rest.starts_with(char::is_whitespace)) {
        Some(name)
    } else {
        None
    }
}

fn indents_after(language: &str, before: &str) -> bool {
    let code = before.trim_end_matches([' ', '\t']);
    if code.ends_with(['(', '[', '{']) {
        return true;
    }
    matches!(language, "tsx" | "jsx" | "html" | "xml") && open_tag_at_end(code).is_some()
}

/// Insert a newline using the document's indent width instead of the editor's
/// display tab width. Mirrors NSH bracket indentation and bracket pairing.
fn newline_with_indent(target: EditorTarget, unit: &str) -> bool {
    let Some((_, api)) = target.api() else {
        return false;
    };
    let text = api.value();
    let selections = api.selections();
    if selections.is_empty() {
        return false;
    }
    let language = store::pane_language(target.split());
    let smart = store::editor_pref(|p| p.editor_options.smart_keys.smart_indent);
    struct Planned {
        start: u32,
        end: u32,
        caret: u32,
        insert: String,
        index: usize,
    }
    let mut planned = Vec::new();
    for (index, selection) in selections.iter().copied().enumerate() {
        let anchor = api.position_to_offset(selection.anchor);
        let head = api.position_to_offset(selection.head);
        let (start, end) = (anchor.min(head), anchor.max(head));
        let (Some(start_b), Some(end_b)) = (
            super::editing::utf16_to_byte(&text, start),
            super::editing::utf16_to_byte(&text, end),
        ) else {
            continue;
        };
        let mut insert = String::from("\n");
        let mut caret = 1u32;
        if smart {
            let line_start = text[..start_b].rfind('\n').map_or(0, |at| at + 1);
            let before = &text[line_start..start_b];
            let indent_len = before
                .bytes()
                .take_while(|b| matches!(b, b' ' | b'\t'))
                .count();
            let indent = &before[..indent_len];
            insert.push_str(indent);
            let opener = before.trim_end_matches([' ', '\t']).chars().next_back();
            let closer = text[end_b..].chars().next();
            let between = matches!(
                (opener, closer),
                (Some('('), Some(')')) | (Some('['), Some(']')) | (Some('{'), Some('}'))
            );
            if between || indents_after(language.as_ref(), before) {
                insert.push_str(unit);
            }
            caret = utf16_len(&insert);
            if between {
                insert.push('\n');
                insert.push_str(indent);
            }
        }
        planned.push(Planned {
            start,
            end,
            caret,
            insert,
            index,
        });
    }
    if planned.is_empty() {
        return false;
    }
    planned.sort_by_key(|item| item.start);
    let edits = planned
        .iter()
        .map(|item| {
            EditorEdit::new(
                EditorRange::new(
                    api.offset_to_position(item.start),
                    api.offset_to_position(item.end),
                ),
                item.insert.clone(),
            )
        })
        .collect();
    api.edit(edits);
    let mut delta = 0i64;
    let mut selections_after = vec![None; selections.len()];
    for item in planned {
        let new_start = (i64::from(item.start) + delta).max(0) as u32;
        let len = utf16_len(&item.insert);
        delta += i64::from(len) - i64::from(item.end - item.start);
        selections_after[item.index] = Some(EditorSelection::caret(
            api.offset_to_position(new_start + item.caret),
        ));
    }
    let mapped: Vec<_> = selections_after.into_iter().flatten().collect();
    if mapped.is_empty() {
        return false;
    }
    api.set_selections(mapped);
    true
}

/// Indent selections with the document's indent width instead of the display
/// tab width. Mirrors NSH's single-line stop and multi-line block behavior.
fn indent_with_width(
    target: EditorTarget,
    unit: &str,
    indent_width: u32,
    tab_width: u32,
    spaces: bool,
) -> bool {
    let Some((_, api)) = target.api() else {
        return false;
    };
    let text = api.value();
    let selections = api.selections();
    if selections.is_empty() {
        return false;
    }
    let unit_width = indent_width.max(1) as usize;
    let single_line = selections
        .iter()
        .all(|selection| selection.anchor.line == selection.head.line);
    if single_line {
        let tab = tab_width.max(1) as usize;
        struct Planned {
            start: u32,
            end: u32,
            insert: String,
            index: usize,
        }
        let mut planned = Vec::new();
        for (index, selection) in selections.iter().copied().enumerate() {
            let anchor = api.position_to_offset(selection.anchor);
            let head = api.position_to_offset(selection.head);
            let (start, end) = (anchor.min(head), anchor.max(head));
            let Some(start_b) = super::editing::utf16_to_byte(&text, start) else {
                continue;
            };
            let insert = if spaces {
                let line_start = text[..start_b].rfind('\n').map_or(0, |at| at + 1);
                let column = visual_column(&text[line_start..start_b], tab);
                " ".repeat(unit_width - column % unit_width)
            } else {
                unit.to_owned()
            };
            planned.push(Planned {
                start,
                end,
                insert,
                index,
            });
        }
        if planned.is_empty() {
            return false;
        }
        planned.sort_by_key(|item| item.start);
        let edits = planned
            .iter()
            .map(|item| {
                EditorEdit::new(
                    EditorRange::new(
                        api.offset_to_position(item.start),
                        api.offset_to_position(item.end),
                    ),
                    item.insert.clone(),
                )
            })
            .collect();
        api.edit(edits);
        let mut delta = 0i64;
        let mut selections_after = vec![None; selections.len()];
        for item in planned {
            let new_start = (i64::from(item.start) + delta).max(0) as u32;
            let len = utf16_len(&item.insert);
            delta += i64::from(len) - i64::from(item.end - item.start);
            selections_after[item.index] = Some(EditorSelection::caret(
                api.offset_to_position(new_start + len),
            ));
        }
        let mapped: Vec<_> = selections_after.into_iter().flatten().collect();
        if mapped.is_empty() {
            return false;
        }
        api.set_selections(mapped);
        return true;
    }
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(index, _)| index + 1))
        .collect();
    let last_line = line_starts.len().saturating_sub(1) as u32;
    let mut lines = Vec::new();
    for selection in &selections {
        let first = selection.anchor.line.min(selection.head.line);
        let last = selection
            .anchor
            .line
            .max(selection.head.line)
            .min(last_line);
        for line in first..=last {
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
    }
    lines.sort_unstable();
    let mut inserts = Vec::new();
    let mut edits = Vec::new();
    for line in lines {
        let start_b = line_starts[line as usize];
        let end_b = line_starts
            .get(line as usize + 1)
            .map_or(text.len(), |next| next - 1);
        if start_b >= end_b {
            continue;
        }
        let start = super::editing::byte_to_utf16(&text, start_b);
        let point = api.offset_to_position(start);
        edits.push(EditorEdit::new(
            EditorRange::new(point, point),
            unit.to_owned(),
        ));
        inserts.push((start, utf16_len(unit)));
    }
    if edits.is_empty() {
        return false;
    }
    let map = |position: u32| -> u32 {
        let mut delta = 0i64;
        for &(start, len) in &inserts {
            if start <= position {
                delta += i64::from(len);
            } else {
                break;
            }
        }
        (i64::from(position) + delta).max(0) as u32
    };
    let mapped_offsets: Vec<(u32, u32)> = selections
        .iter()
        .map(|selection| {
            (
                map(api.position_to_offset(selection.anchor)),
                map(api.position_to_offset(selection.head)),
            )
        })
        .collect();
    api.edit(edits);
    let mapped: Vec<_> = mapped_offsets
        .into_iter()
        .map(|(anchor, head)| {
            EditorSelection::new(api.offset_to_position(anchor), api.offset_to_position(head))
        })
        .collect();
    api.set_selections(mapped);
    true
}

pub(super) fn bind(target: EditorTarget, focused: Signal<bool>) -> Signal<u64> {
    let revision = signal(0u64);
    let settings = computed(|| store::editor_pref(|p| p.editor_options.smart_keys));
    let indentation = computed(move || {
        let split = target.split();
        let (indent_width, spaces) = store::format::indent(split);
        let tab_width = store::format::tab_width(split);
        (indent_width, spaces, tab_width)
    });
    effect(move || {
        if !focused.get() || target.locked() || crate::modals::is_open() {
            return;
        }
        let _ = revision.get();
        let options = settings.get();
        let (indent_width, spaces, tab_width) = indentation.get();
        let custom_indent = indent_width != tab_width;
        let custom_newline = custom_indent && options.smart_indent;
        let unit = indent_unit(indent_width, tab_width, spaces);
        for key in ["tab", "enter", "space"] {
            let unit = unit.clone();
            let custom = match key {
                "tab" => custom_indent,
                "enter" => custom_newline,
                _ => false,
            };
            if super::templates::ready(target, key)
                || (key == "tab" && super::templates::has_session(target))
                || extra(target, key, options).is_some()
                || custom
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
                            "tab" if custom_indent => {
                                indent_with_width(target, &unit, indent_width, tab_width, spaces);
                            }
                            "tab" => api.run(EditorCommand::Indent),
                            "enter" if custom_newline => {
                                newline_with_indent(target, &unit);
                            }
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

    #[component]
    fn IndentWidthFixture() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor_arkts("\tif (x) {");
        store::seed_smart_keys(SmartKeys::default());
        store::seed_language_style(
            open_deveco_core::LanguageId::ArkTs,
            Some(open_deveco_core::model::LanguageStyle {
                tab_width: 4,
                indent_width: 2,
                spaces: true,
                ..Default::default()
            }),
        );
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
    fn enter_and_tab_use_indent_width_in_mixed_indentation() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<IndentWidthFixture>());
        config.environment.os = nsh_core::platform::Os::Linux;
        let mut app = nsh_testing::Headless::start(config).expect("indent width");
        app.wait_for("id:workspace-editor")?;
        app.press("id:editor-tab-0")?;
        app.press_key("end")?;
        app.wait_for("Caret (1, 10)")?;
        app.press_key("enter")?;
        app.wait_for(r#"Buffer "\tif (x) {\n\t  ""#)?;
        app.wait_for("Caret (2, 4)")?;
        app.press_key("tab")?;
        app.wait_for(r#"Buffer "\tif (x) {\n\t    ""#)?;
        app.wait_for("Caret (2, 6)")
    }

    #[test]
    fn indent_unit_uses_indent_width_with_tab_width() {
        assert_eq!(indent_unit(2, 4, true), "  ");
        assert_eq!(indent_unit(2, 4, false), "  ");
        assert_eq!(indent_unit(4, 4, false), "\t");
        assert_eq!(indent_unit(6, 4, false), "\t  ");
        assert_eq!(indent_unit(6, 4, true), "      ");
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
