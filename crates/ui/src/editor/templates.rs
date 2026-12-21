//! Resolve plain-text template variables once and expand an abbreviation as
//! one editor edit. Replacement values never become additional expressions.
use crate::{plugins::EditorTarget, store};
use nsh_base::editor::{EditorEdit, EditorPosition, EditorRange, EditorSelection};
use open_deveco_core::model::{ExpansionKey, LiveTemplate, LiveTemplates};
use std::{path::Path, sync::LazyLock};

pub(crate) fn render(
    text: &str,
    file: &Path,
    project: &str,
    live: bool,
) -> (String, Option<usize>) {
    static VARIABLE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"\$\{(?:NAME|FILE_NAME|PROJECT_NAME)\}|\$END\$|\$\$").unwrap()
    });
    let mut output = String::new();
    let mut caret = None;
    let mut offset = 0;
    for variable in VARIABLE.find_iter(text) {
        output.push_str(&text[offset..variable.start()]);
        match variable.as_str() {
            "${NAME}" => output.push_str(
                file.file_stem()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default(),
            ),
            "${FILE_NAME}" => output.push_str(
                file.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default(),
            ),
            "${PROJECT_NAME}" => output.push_str(project),
            "$END$" if live => {
                caret.get_or_insert(output.len());
            }
            "$$" if live => output.push('$'),
            other => output.push_str(other),
        }
        offset = variable.end();
    }
    output.push_str(&text[offset..]);
    (output, caret)
}

fn line_prefix(text: &str, cursor: EditorPosition) -> Option<&str> {
    let line = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .split('\n')
        .nth(cursor.line as usize)?;
    let mut offset = 0;
    let mut column = 0;
    for ch in line.chars() {
        if column >= cursor.column {
            break;
        }
        column += ch.len_utf16() as u32;
        offset += ch.len_utf8();
    }
    (column == cursor.column).then_some(&line[..offset])
}

fn find<'a>(
    items: &'a LiveTemplates,
    language: &str,
    key: ExpansionKey,
    prefix: &str,
) -> Option<&'a LiveTemplate> {
    items.items.iter().find(|t| {
        t.enabled
            && t.key.unwrap_or(items.key) == key
            && !t.abbreviation.is_empty()
            && (t.language.is_empty() || language == t.language)
            && prefix.strip_suffix(&t.abbreviation).is_some_and(|before| {
                !before.ends_with(|ch: char| ch == '_' || ch == '$' || ch.is_alphanumeric())
            })
    })
}

fn resolve(target: EditorTarget, key: &str, apply: bool) -> bool {
    let key = match key {
        "tab" => ExpansionKey::Tab,
        "enter" => ExpansionKey::Enter,
        "space" => ExpansionKey::Space,
        _ => return false,
    };
    let language = store::pane_language(target.split());
    if !store::editor_pref(|p| {
        let list = &p.customization.live_templates;
        list.items.iter().any(|t| {
            t.enabled
                && t.key.unwrap_or(list.key) == key
                && (t.language.is_empty() || t.language == language.as_str())
        })
    }) || !target.visible()
        || target.locked()
    {
        return false;
    }
    let Some((_, api)) = target.api() else {
        return false;
    };
    let selections = api.selections();
    let [selection] = selections.as_slice() else {
        return false;
    };
    if selection.anchor != selection.head {
        return false;
    }
    let text = store::pane_content(target.split());
    let Some(before) = line_prefix(&text, selection.head) else {
        return false;
    };
    let matched = store::editor_pref(|p| {
        find(&p.customization.live_templates, &language, key, before).cloned()
    });
    let Some(item) = matched else { return false };
    if !apply {
        return true;
    }
    let Some(path) = store::pane_path(target.split()) else {
        return false;
    };
    if api.value() != store::format::display(text.clone()).as_str() {
        return false;
    }
    let mut start = selection.head;
    start.column -= item.abbreviation.encode_utf16().count() as u32;
    let indent = &before[..before.len() - before.trim_start().len()];
    let body = item.text.replace('\n', &format!("\n{indent}"));
    let (replacement, caret) = render(&body, &path, &store::project_name(), true);
    let mut end = start;
    super::advance(&mut end, &replacement[..caret.unwrap_or(replacement.len())]);
    api.edit(vec![EditorEdit::new(
        EditorRange::new(start, selection.head),
        replacement,
    )]);
    api.set_selections(vec![EditorSelection::caret(end)]);
    api.focus();
    true
}

pub(crate) fn ready(target: EditorTarget, key: &str) -> bool {
    resolve(target, key, false)
}
pub(crate) fn expand(target: EditorTarget, key: &str) -> bool {
    resolve(target, key, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn templates_are_scoped_and_substitutions_are_not_interpreted() {
        let mut items = LiveTemplates::default();
        let lang = "arkts";
        let tab = ExpansionKey::Tab;
        assert!(find(&items, lang, tab, "  logd").is_some());
        assert!(find(&items, "cpp", tab, "logd").is_none());
        assert!(find(&items, lang, tab, "catalogd").is_none());
        items.key = ExpansionKey::Enter;
        assert!(find(&items, lang, tab, "logd").is_none());
        items.items[0].key = Some(tab);
        assert!(find(&items, lang, tab, "logd").is_some());
        items.items[0].enabled = false;
        assert!(find(&items, lang, tab, "logd").is_none());
        assert_eq!(
            line_prefix("a\n😀 logd()", EditorPosition::new(1, 7)),
            Some("😀 logd")
        );
        assert_eq!(line_prefix("😀", EditorPosition::new(0, 1)), None);
        let (out, index) = render(
            "${PROJECT_NAME} ${NAME}($END$) $$",
            Path::new("entry/Test.ets"),
            "$END$",
            true,
        );
        assert_eq!(out, "$END$ Test() $");
        assert_eq!(index, Some(11));
    }
}

#[cfg(test)]
mod integration {
    use super::*;
    use crate::controls::secondary_button;
    use nsh_base::editor::EditorCommand;
    use nsh_core::prelude::*;
    use nsh_testing::Headless;
    #[component]
    fn TemplateFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor_arkts("  logd");
        store::set_language(Some(open_deveco_core::LanguageId::ArkTs));
        let active = EditorTarget::Primary;
        let handle = active.mount();
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Expand template", move || {
                let api = active.api().unwrap().1;
                api.set_selections(vec![EditorSelection::caret(EditorPosition::new(0, 6))]);
                assert!(!ready(active, "enter"));
                assert!(ready(active, "tab"));
                assert!(expand(active, "tab"));
            }))
            .child(secondary_button("Undo expansion", move || {
                let api = active.api().unwrap().1;
                assert_eq!(api.selections()[0].head, EditorPosition::new(0, 16));
                api.run(EditorCommand::Undo);
            }))
            .child(text(|| format!("content {}", store::active_content())))
            .child(
                nsh_base::editor()
                    .component_ref(&handle)
                    .w_full()
                    .h(px(250.))
                    .value(|| Some(store::active_content()))
                    .on_change(move |s: &SharedString| {
                        active.changed(None);
                        store::update_active_content(s.clone());
                    })
                    .on_selection_change(move |s: &Vec<EditorSelection>| active.changed(Some(s))),
            )
    }
    #[test]
    fn editor_expansion_moves_caret_and_undo_preserves_indentation() -> Result<(), String> {
        let mut ui = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            TemplateFixture,
        >()))
        .expect("Live template editor");
        ui.wait_for("Expand template")?;
        ui.press("Expand template")?;
        ui.wait_for("content   console.debug()")?;
        ui.press("Undo expansion")?;
        ui.wait_for("content   logd")?;
        Ok(())
    }
}
