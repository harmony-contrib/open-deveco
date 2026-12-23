//! Live templates, postfix completion and the Cmd+J / Cmd+Alt+J dialog.
//!
//! Template bodies come from the language service as plain text. Replacement
//! values are never interpreted as template syntax.
use crate::{plugins::EditorTarget, services::app_services, store};
use nsh_base::editor::{EditorApi, EditorEdit, EditorPosition, EditorRange, EditorSelection};
use nsh_core::prelude::*;
use open_deveco_core::model::{ExpansionKey, LiveTemplate, LiveTemplates};
use open_deveco_core::{
    ExpandedTemplate, LiveTemplateItem, LiveTemplateVariables, TemplateTabstop, TextPosition,
};
use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
};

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

fn is_script(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("ets" | "ts" | "mts" | "cts" | "tsx" | "js" | "jsx" | "mjs" | "cjs")
    )
}

fn display_text(text: &SharedString) -> String {
    store::format::display(text.clone()).to_string()
}

fn position_at(base: EditorPosition, text: &str, target_units: usize) -> EditorPosition {
    let mut pos = base;
    let mut units = 0usize;
    for ch in text.chars() {
        if units >= target_units {
            break;
        }
        if ch == '\n' {
            pos.line += 1;
            pos.column = 0;
            units += 1;
        } else {
            let len = ch.len_utf16();
            pos.column += len as u32;
            units += len;
        }
    }
    pos
}

fn line_indent(text: &str, line: u32) -> String {
    text.split('\n')
        .nth(line as usize)
        .unwrap_or_default()
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

fn indent_expanded(expanded: ExpandedTemplate, indent: &str) -> ExpandedTemplate {
    let ExpandedTemplate {
        text: raw_text,
        tabstops: raw_stops,
        end: raw_end,
    } = expanded;
    if indent.is_empty() || !raw_text.contains('\n') {
        return ExpandedTemplate {
            text: raw_text,
            tabstops: raw_stops,
            end: raw_end,
        };
    }
    let indent_units = indent.encode_utf16().count();
    let offset = |old: usize| -> usize {
        let mut seen = 0usize;
        let mut next = 0usize;
        for ch in raw_text.chars() {
            if seen >= old {
                break;
            }
            let units = ch.len_utf16();
            seen += units;
            next += units;
            if ch == '\n' {
                next += indent_units;
            }
        }
        next
    };
    let text = raw_text.replace('\n', &format!("\n{indent}"));
    let tabstops = raw_stops
        .into_iter()
        .map(|stop| TemplateTabstop {
            index: stop.index,
            start: offset(stop.start),
            end: offset(stop.end),
        })
        .collect();
    ExpandedTemplate {
        text,
        tabstops,
        end: offset(raw_end),
    }
}

#[derive(Clone, Default)]
struct TabSession {
    target: Option<EditorTarget>,
    path: Option<PathBuf>,
    stops: Vec<(EditorPosition, EditorPosition)>,
    active: Option<EditorSelection>,
    end: EditorPosition,
}

fn session() -> Signal<TabSession> {
    crate::projects::local::<TabSession>()
}

/// Apply a rendered expansion at `range` and select its first tabstop.
fn apply_expanded(
    target: EditorTarget,
    path: &Path,
    range: EditorRange,
    mut expanded: ExpandedTemplate,
) -> bool {
    let Some((_, api)) = target.api() else {
        return false;
    };
    let text = display_text(&store::pane_content(target.split()));
    if api.value() != text.as_str() {
        return false;
    }
    let indent = line_indent(&text, range.start.line);
    expanded = indent_expanded(expanded, &indent);
    let mut stops = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for stop in &expanded.tabstops {
        if stop.index == 0 || !seen.insert(stop.index) {
            continue;
        }
        let start = position_at(range.start, &expanded.text, stop.start);
        let end = position_at(range.start, &expanded.text, stop.end);
        stops.push((start, end));
    }
    let end = position_at(range.start, &expanded.text, expanded.end);
    let first = stops
        .first()
        .map(|&(start, end)| {
            if start == end {
                EditorSelection::caret(start)
            } else {
                EditorSelection::new(start, end)
            }
        })
        .unwrap_or_else(|| EditorSelection::caret(end));
    api.edit(vec![EditorEdit::new(range, expanded.text)]);
    api.set_selections(vec![first]);
    api.focus();
    if stops.len() > 1 || (stops.len() == 1 && end != stops[0].1) {
        session().set(TabSession {
            target: Some(target),
            path: Some(path.to_path_buf()),
            stops,
            active: Some(first),
            end,
        });
    } else {
        session().set(TabSession::default());
    }
    true
}

pub(crate) fn has_session(target: EditorTarget) -> bool {
    let path = store::pane_path(target.split());
    session().with(|s| s.target == Some(target) && s.path == path)
}

/// Move to the next tabstop of the active template session.
pub(crate) fn advance_tabstop(target: EditorTarget) -> bool {
    let path = store::pane_path(target.split());
    let Some((_, api)) = target.api() else {
        return false;
    };
    let selections = api.selections();
    let state = session().with_untracked(|s| s.clone());
    if state.target != Some(target) || state.path != path {
        return false;
    }
    let Some(active) = state.active else {
        return false;
    };
    if selections.len() != 1 || selections[0] != active {
        session().set(TabSession::default());
        return false;
    }
    let current = state
        .stops
        .iter()
        .position(|&(start, end)| {
            let sel = if start == end {
                EditorSelection::caret(start)
            } else {
                EditorSelection::new(start, end)
            };
            sel == active
        })
        .unwrap_or(0);
    if let Some(&(start, end)) = state.stops.get(current + 1) {
        let selection = if start == end {
            EditorSelection::caret(start)
        } else {
            EditorSelection::new(start, end)
        };
        api.set_selections(vec![selection]);
        session().update(|s| s.active = Some(selection));
    } else {
        api.set_selections(vec![EditorSelection::caret(state.end)]);
        session().set(TabSession::default());
    }
    api.focus();
    true
}

fn try_postfix(target: EditorTarget, api: &EditorApi, key: &str, apply: bool) -> bool {
    if key != "tab" {
        return false;
    }
    let Some(path) = store::pane_path(target.split()) else {
        return false;
    };
    if !is_script(&path) {
        return false;
    }
    let selections = api.selections();
    let [selection] = selections.as_slice() else {
        return false;
    };
    if selection.anchor != selection.head {
        return false;
    }
    let text = display_text(&store::pane_content(target.split()));
    if api.value() != text.as_str() {
        return false;
    }
    let custom = store::editor_pref(|p| p.customization.postfix_templates.clone());
    let pos = TextPosition {
        line: selection.head.line,
        column: selection.head.column,
    };
    let expansion = app_services()
        .lsp
        .postfix_expansion(&path, &text, pos, &custom)
        .ok()
        .flatten();
    let Some(expansion) = expansion else {
        return false;
    };
    if !apply {
        return true;
    }
    let range = EditorRange::new(
        EditorPosition::new(expansion.range.start.line, expansion.range.start.column),
        EditorPosition::new(expansion.range.end.line, expansion.range.end.column),
    );
    apply_expanded(target, &path, range, expansion.expanded)
}

fn resolve(target: EditorTarget, key: &str, apply: bool) -> bool {
    let key_name = match key {
        "tab" => ExpansionKey::Tab,
        "enter" => ExpansionKey::Enter,
        "space" => ExpansionKey::Space,
        _ => return false,
    };
    if !target.visible() || target.locked() {
        return false;
    }
    let Some((_, api)) = target.api() else {
        return false;
    };
    if key == "tab" && try_postfix(target, &api, key, apply) {
        return true;
    }
    let language = store::pane_language(target.split());
    if !store::editor_pref(|p| {
        let list = &p.customization.live_templates;
        list.items.iter().any(|t| {
            t.enabled
                && t.key.unwrap_or(list.key) == key_name
                && (t.language.is_empty() || t.language == language.as_str())
        })
    }) {
        return false;
    }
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
        find(&p.customization.live_templates, &language, key_name, before).cloned()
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

#[derive(Clone, Default)]
struct CatalogState {
    open: bool,
    surround: bool,
    query: String,
    items: Vec<LiveTemplateItem>,
}

fn catalog_state() -> Signal<CatalogState> {
    crate::projects::local::<CatalogState>()
}

fn filtered(state: &CatalogState) -> Vec<LiveTemplateItem> {
    let query = state.query.trim().to_ascii_lowercase();
    state
        .items
        .iter()
        .filter(|item| {
            query.is_empty()
                || item.abbreviation.to_ascii_lowercase().contains(&query)
                || item.description.to_ascii_lowercase().contains(&query)
        })
        .cloned()
        .collect()
}

fn class_name_at(content: &str, offset: usize) -> String {
    let prefix = &content[..offset.min(content.len())];
    let name_after = |text: &str, keyword: &str| -> Option<(usize, String)> {
        let idx = text.rfind(keyword)?;
        let rest = text[idx + keyword.len()..].trim_start();
        let name: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
            .collect();
        (!name.is_empty()).then_some((idx, name))
    };
    let nearest = ["struct ", "class ", "interface "]
        .into_iter()
        .filter_map(|keyword| name_after(prefix, keyword))
        .max_by_key(|(idx, _)| *idx)
        .or_else(|| {
            ["struct ", "class ", "interface "]
                .into_iter()
                .filter_map(|keyword| name_after(content, keyword))
                .max_by_key(|(idx, _)| *idx)
        });
    nearest.map(|(_, name)| name).unwrap_or_default()
}

fn byte_offset(text: &str, pos: EditorPosition) -> Option<usize> {
    let Some(line) = text.lines().nth(pos.line as usize) else {
        return (pos.column == 0 && text.ends_with('\n'))
            .then_some(text.len())
            .or_else(|| empty_line_offset(text, pos.line));
    };
    let line_start = line_start_offset(text, pos.line);
    let mut column = 0u32;
    for (idx, ch) in line.char_indices() {
        if column >= pos.column {
            return Some(line_start + idx);
        }
        if column + ch.len_utf16() as u32 > pos.column {
            return None;
        }
        column += ch.len_utf16() as u32;
    }
    (column == pos.column).then_some(line_start + line.len())
}

fn empty_line_offset(text: &str, line: u32) -> Option<usize> {
    let mut offset = 0usize;
    for (idx, part) in text.split_inclusive('\n').enumerate() {
        if idx as u32 == line {
            return Some(offset);
        }
        offset += part.len();
    }
    (line as usize == text.split('\n').count().saturating_sub(1)).then_some(text.len())
}

fn line_start_offset(text: &str, line: u32) -> usize {
    let mut offset = 0usize;
    for (idx, part) in text.split_inclusive('\n').enumerate() {
        if idx as u32 == line {
            return offset;
        }
        offset += part.len();
    }
    text.len()
}

/// Open the Insert Live Template (false) or Surround with Live Template (true) dialog.
pub(crate) fn open_catalog(surround: bool) {
    let target = EditorTarget::active();
    if !target.visible() || target.locked() {
        return;
    }
    let Some((_, api)) = target.api() else {
        return;
    };
    let Some(path) = store::pane_path(target.split()) else {
        return;
    };
    let text = display_text(&store::pane_content(target.split()));
    let Some(selection) = api.selections().last().copied() else {
        return;
    };
    let custom = store::editor_pref(|p| p.customization.live_templates.items.clone());
    let pos = TextPosition {
        line: selection.head.line,
        column: selection.head.column,
    };
    let mut items = app_services()
        .lsp
        .live_template_catalog(&path, &text, pos, &custom)
        .unwrap_or_default();
    if surround {
        items.retain(|item| item.body.contains("$SELECTION$"));
    }
    catalog_state().set(CatalogState {
        open: true,
        surround,
        query: String::new(),
        items,
    });
    api.blur();
}

pub(crate) fn catalog_open() -> bool {
    catalog_state().with(|c| c.open)
}
pub(crate) fn catalog_surround() -> bool {
    catalog_state().with(|c| c.surround)
}
pub(crate) fn catalog_query() -> String {
    catalog_state().with(|c| c.query.clone())
}
pub(crate) fn set_catalog_query(value: String) {
    catalog_state().update(|c| {
        c.query = value;
    });
}
pub(crate) fn catalog_matching() -> Vec<LiveTemplateItem> {
    catalog_state().with(filtered)
}
pub(crate) fn close_catalog() {
    catalog_state().update(|c| c.open = false);
    EditorTarget::active().focus_source();
}

/// Apply the item at `index` from the currently filtered dialog list.
pub(crate) fn choose_catalog(index: usize) {
    let state = catalog_state().with_untracked(|c| c.clone());
    let Some(item) = filtered(&state).get(index).cloned() else {
        return;
    };
    catalog_state().set(CatalogState::default());
    apply_item(item, state.surround);
}

fn local_fallback(body: &str, path: &Path, vars: &LiveTemplateVariables) -> ExpandedTemplate {
    let replaced = body
        .replace("$SELECTION$", &vars.selection)
        .replace("$CLASS_NAME$", &vars.class_name)
        .replace("$FILE_NAME$", &vars.file_name)
        .replace("$PROJECT_NAME$", &vars.project_name);
    let (text, caret) = render(&replaced, path, &vars.project_name, true);
    let end = caret.unwrap_or_else(|| text.encode_utf16().count());
    ExpandedTemplate {
        text,
        tabstops: Vec::new(),
        end,
    }
}

fn apply_item(item: LiveTemplateItem, surround: bool) {
    let target = EditorTarget::active();
    if !target.visible() || target.locked() {
        return;
    }
    let Some((_, api)) = target.api() else {
        return;
    };
    let Some(path) = store::pane_path(target.split()) else {
        return;
    };
    let text = display_text(&store::pane_content(target.split()));
    if api.value() != text.as_str() {
        return;
    }
    let Some(selection) = api.selections().last().copied() else {
        return;
    };
    let start = selection.anchor.min(selection.head);
    let end = selection.anchor.max(selection.head);
    let uses_selection = surround || item.body.contains("$SELECTION$");
    let range = if uses_selection {
        EditorRange::new(start, end)
    } else {
        EditorRange::new(selection.head, selection.head)
    };
    let selected = if start != end {
        byte_offset(&text, start)
            .zip(byte_offset(&text, end))
            .and_then(|(a, b)| text.get(a..b))
            .unwrap_or_default()
            .to_owned()
    } else {
        String::new()
    };
    let offset = byte_offset(&text, range.start).unwrap_or(0);
    let vars = LiveTemplateVariables {
        selection: selected,
        file_name: path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned(),
        class_name: class_name_at(&text, offset),
        project_name: store::project_name().to_string(),
    };
    let expanded = app_services()
        .lsp
        .expand_live_template(&item.body, &vars)
        .unwrap_or_else(|_| local_fallback(&item.body, &path, &vars));
    apply_expanded(target, &path, range, expanded);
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

    #[test]
    fn indenting_preserves_tabstop_offsets() {
        let expanded = ExpandedTemplate {
            text: "if (x) {\n  ${1}\n}".replace("${1}", "body"),
            tabstops: vec![TemplateTabstop {
                index: 1,
                start: 11,
                end: 15,
            }],
            end: 16,
        };
        let out = indent_expanded(expanded, "  ");
        assert_eq!(out.text, "if (x) {\n    body\n  }");
        let stop = out.tabstops[0];
        let offset = |units: usize| -> usize {
            let mut seen = 0usize;
            for (idx, ch) in out.text.char_indices() {
                if seen == units {
                    return idx;
                }
                seen += ch.len_utf16();
            }
            out.text.len()
        };
        assert_eq!(&out.text[offset(stop.start)..offset(stop.end)], "body");
        assert_eq!(&out.text[offset(out.end)..], "}");
    }

    #[test]
    fn fallback_expansion_substitutes_runtime_variables() {
        let vars = LiveTemplateVariables {
            selection: "selected".into(),
            file_name: "Index.ets".into(),
            class_name: "Home".into(),
            project_name: "Demo".into(),
        };
        let out = local_fallback(
            "$SELECTION$ in $CLASS_NAME$ ($FILE_NAME$) $END$",
            Path::new("Index.ets"),
            &vars,
        );
        assert_eq!(out.text, "selected in Home (Index.ets) ");
        assert_eq!(out.end, out.text.encode_utf16().count());
    }
}

#[cfg(test)]
mod integration {
    use super::*;
    use crate::controls::secondary_button;
    use nsh_base::editor::EditorCommand;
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
