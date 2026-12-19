//! Only the host owns editor handles and ranges. A guest can request a
//! replacement of the original selection, never pick its own write target.
use std::{path::PathBuf, rc::Rc};

use nsh_base::editor::{
    Editor, EditorApi, EditorContextMenuEvent, EditorDecoration, EditorEdit, EditorPosition,
    EditorRange, EditorSelection,
};
use nsh_core::element::{
    StyleRefinement,
    desktop::{MenuItem, popup_menu_at},
};
use nsh_core::prelude::*;
use open_deveco_core::plugin::{Context, Request};

use crate::{highlighter, store, theme};

use super::{commands::dispatch, controller::catalog};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum EditorTarget {
    #[default]
    Primary,
    Split,
}

#[derive(Clone)]
pub(crate) enum Target {
    Editor(EditorTarget),
    Tab(usize),
    Tree { name: SharedString, is_dir: bool },
}

#[derive(Clone, Default)]
struct EditorState {
    handle: Option<ComponentRef<Editor>>,
    revision: u64,
    has_selection: bool,
}

#[derive(Clone, Default)]
struct Editors([EditorState; 2]);

impl EditorTarget {
    pub(crate) fn mount(self) -> ComponentRef<Editor> {
        let handle = component_ref::<Editor>();
        crate::projects::local::<Editors>().update(|editors| {
            let state = &mut editors.0[self as usize];
            state.handle = Some(handle);
            state.has_selection = false;
            state.revision += 1;
        });
        handle
    }

    pub(crate) fn focus_source(self) {
        if let Some((_, api)) = self.api() {
            api.focus();
        }
    }

    pub(crate) fn focused(self) {
        crate::projects::local::<Self>().set(self);
    }

    pub(crate) fn changed(self, selections: Option<&[EditorSelection]>) {
        crate::projects::local::<Editors>().update(|editors| {
            let state = &mut editors.0[self as usize];
            state.revision += 1;
            if let Some(selections) = selections {
                state.has_selection = selections.last().is_some_and(|s| s.anchor != s.head);
            }
        });
    }

    pub(crate) fn index(self) -> Option<usize> {
        match self {
            Self::Primary => store::active_file_index(),
            Self::Split => store::split_file_index(),
        }
    }

    pub(crate) fn api(self) -> Option<(u64, Rc<EditorApi>)> {
        crate::projects::local::<Editors>().with_untracked(|editors| {
            let editor = &editors.0[self as usize];
            Some((editor.revision, editor.handle?.api()?))
        })
    }

    pub(crate) fn syntax(self) -> Memo<Vec<EditorDecoration>> {
        // A cursor move also updates IdeState. Only recompute highlight ranges
        // when the document, language or theme actually changed.
        let document = computed(move || match self {
            Self::Primary => (store::active_content(), store::active_editor_language()),
            Self::Split => (store::split_content(), store::split_editor_language()),
        });
        computed(move || {
            let snapshot = catalog();
            if !theme::use_plugin_syntax(snapshot.active_theme.as_deref())
                || theme::active_plugin_theme(&snapshot).is_none_or(|t| t.syntax.is_empty())
            {
                return Vec::new();
            }
            let (content, language) = document.get();
            let spans = highlighter::syntax_colors(snapshot.generation, &language, &content);
            // Stream through disjoint spans once. NSH positions count UTF-16
            // code units whereas the tokenizer returns UTF-8 byte ranges.
            let mut cursor = 0;
            let mut position = EditorPosition::default();
            spans
                .into_iter()
                .filter_map(|(range, value)| {
                    let gap = content.get(cursor..range.start)?;
                    let text = content.get(range.clone())?;
                    advance(&mut position, gap);
                    let start = position;
                    advance(&mut position, text);
                    cursor = range.end;
                    let mut decoration = EditorDecoration::default();
                    decoration.range = EditorRange::new(start, position);
                    decoration.style =
                        Some(StyleRefinement::default().text_color(rgb(value)).into());
                    Some(decoration)
                })
                .collect()
        })
    }
}

fn advance(position: &mut EditorPosition, text: &str) {
    for ch in text.chars() {
        if ch == '\n' {
            position.line += 1;
            position.column = 0;
        } else {
            position.column += ch.len_utf16() as u32;
        }
    }
}

pub(crate) fn byte_at(text: &str, position: EditorPosition) -> Option<usize> {
    let mut cursor = EditorPosition::default();
    for (index, ch) in text.char_indices() {
        if cursor == position {
            return Some(index);
        }
        if cursor > position {
            return None;
        }
        advance(&mut cursor, &text[index..index + ch.len_utf8()]);
    }
    (cursor == position).then_some(text.len())
}

fn selection_range(selection: EditorSelection) -> EditorRange {
    EditorRange::new(
        selection.head.min(selection.anchor),
        selection.head.max(selection.anchor),
    )
}

pub(super) struct EditGuard {
    target: EditorTarget,
    path: PathBuf,
    revision: u64,
    selection: EditorSelection,
    original: SharedString,
}

impl EditGuard {
    pub(super) fn apply(self, replacement: String) -> Option<()> {
        if self.target == EditorTarget::Primary && super::custom_editor::is_open() {
            return None;
        }
        let (revision, api) = self.target.api()?;
        let file = store::plugin_file(self.target.index()?)?;
        if self.revision != revision
            || file.full_path != self.path
            || file.content.as_ref()? != &self.original
            || api.selections().last()? != &self.selection
            || api.value() != self.original.as_str()
            || self.selection.head == self.selection.anchor
        {
            return None;
        }
        api.edit(vec![EditorEdit::new(
            selection_range(self.selection),
            replacement,
        )]);
        api.focus();
        Some(())
    }
}

impl Target {
    /// Keep the last editor target while the palette or toolbar has focus.
    pub(super) fn focused() -> Self {
        let focused = crate::projects::local::<EditorTarget>().get();
        if focused == EditorTarget::Split && store::split_mode().is_some() {
            Self::Editor(EditorTarget::Split)
        } else {
            Self::Editor(EditorTarget::Primary)
        }
    }

    pub(super) fn context(&self) -> Context {
        let (name, is_dir, selected, editable) = match self {
            Self::Editor(editor) => {
                let file = editor.index().and_then(store::plugin_file);
                let selected = crate::projects::local::<Editors>()
                    .with(|e| e.0[*editor as usize].has_selection);
                let open = file.is_some();
                let primary = *editor == EditorTarget::Primary;
                (
                    file.map(|f| f.display_name).unwrap_or_default(),
                    false,
                    selected && open && !(primary && super::custom_editor::is_open()),
                    open && !(primary && super::custom_editor::read_only()),
                )
            }
            Self::Tab(idx) => (
                store::plugin_file(*idx)
                    .map(|f| f.display_name)
                    .unwrap_or_default(),
                false,
                false,
                false,
            ),
            Self::Tree { name, is_dir } => (name.clone(), *is_dir, false, false),
        };
        let language = if !name.is_empty() && !is_dir {
            store::plugin_language_id(&name)
        } else {
            String::new()
        };
        Context {
            language,
            filename: name.to_string(),
            editor_view: String::new(),
            has_selection: selected,
            is_dir,
            read_only: !editable,
        }
    }

    pub(super) fn capture(&self, request: &mut Request, read_text: bool) -> Option<EditGuard> {
        let Self::Editor(target) = self else {
            return None;
        };
        let (revision, api) = target.api()?;
        let file = store::plugin_file(target.index()?)?;
        let original = file.content?;
        if read_text {
            request.text = original.to_string();
        }
        if *target == EditorTarget::Primary && super::custom_editor::is_open() {
            return None;
        }
        let selection = api.selections().last().copied()?;
        request.line = selection.head.line;
        request.column = selection.head.column;
        if selection.anchor == selection.head {
            return None;
        }
        let range = selection_range(selection);
        let start = byte_at(&original, range.start)?;
        let end = byte_at(&original, range.end)?;
        request.selection = original.get(start..end)?.to_owned();
        Some(EditGuard {
            target: *target,
            revision,
            selection,
            path: file.full_path,
            original,
        })
    }
}

pub(crate) fn source_open() -> bool {
    crate::store::analysis::active_package().is_none() && !super::custom_editor::is_open()
}

pub(crate) fn refactor_range() -> Option<open_deveco_core::TextRange> {
    let (_, api) = EditorTarget::Primary.api()?;
    let selection = api.selections().last().copied()?;
    let convert = |p: EditorPosition| open_deveco_core::TextPosition {
        line: p.line,
        column: p.column,
    };
    Some(open_deveco_core::TextRange {
        start: convert(selection.anchor.min(selection.head)),
        end: convert(selection.anchor.max(selection.head)),
    })
}

pub(crate) fn editor_menu(editor: EditorTarget, event: &EditorContextMenuEvent) {
    let target = Target::Editor(editor);
    let actions = catalog().actions("editor.context", &target.context());
    let mut items = if editor == EditorTarget::Primary {
        super::annotations::menu(event.position)
    } else {
        Vec::new()
    };
    if editor == EditorTarget::Primary {
        items.extend(store::cursor_menu(event.position.line));
        if store::source::available() {
            items.push(MenuItem::submenu(
                nsh_core::t!("menu.refactor"),
                crate::app_menu::source_actions(false, true),
            ));
            items.push(MenuItem::submenu(
                nsh_core::t!("source.generate"),
                crate::app_menu::source_actions(true, true),
            ));
        }
        items.push(MenuItem::submenu(
            nsh_core::t!("menu.navigate"),
            crate::app_menu::navigation_actions(true),
        ));
    }
    if editor == EditorTarget::Primary && source_open() {
        let at = open_deveco_core::TextPosition {
            line: event.position.line,
            column: event.position.column,
        };
        if store::cpp::is_cpp() {
            items.push(MenuItem::new(nsh_core::t!("cpp.switch")).on_select(store::cpp::switch));
            items.push(MenuItem::new(nsh_core::t!("cpp.import")).on_select(store::cpp::hierarchy));
            items.push(MenuItem::submenu(
                nsh_core::t!("cpp.generate"),
                store::cpp::ACTIONS.map(|kind| {
                    MenuItem::new(nsh_core::t!(store::cpp::generate_key(kind)))
                        .on_select(move || store::cpp::generate_at(kind, at))
                }),
            ));
            items.push(MenuItem::submenu(
                nsh_core::t!("menu.refactor"),
                [
                    MenuItem::new(nsh_core::t!("modals.rename_symbol_title"))
                        .on_select(store::begin_rename_symbol_at_cursor),
                    MenuItem::new(nsh_core::t!("modals.code_actions_title"))
                        .on_select(store::request_code_actions_at_cursor),
                ],
            ));
        } else if store::cpp::cmake() {
            items.push(
                MenuItem::new(nsh_core::t!("cpp.insert"))
                    .on_select(move || store::cpp::insert_at(at)),
            );
        }
    }
    if editor == EditorTarget::Primary && store::refactor::available() {
        items.push(MenuItem::new(nsh_core::t!("refactor.open")).on_select(store::refactor::open));
    }
    if let Some(file) = editor.index().and_then(store::plugin_file)
        && file.path.ends_with(".ets")
        && !file.path.ends_with(".test.ets")
    {
        use open_deveco_core::TestKind::*;
        let line = event.position.line.saturating_add(1);
        for (key, kind, mock) in [
            ("testing.create_local", LocalTest, false),
            ("testing.create_instrument", OhosInstrumentTest, false),
            ("testing.create_mock", LocalTest, true),
        ] {
            let path = file.full_path.clone();
            items.push(
                MenuItem::new(nsh_core::t!(key))
                    .disabled(store::build_busy() || store::debug_active())
                    .on_select(move || {
                        editor.focused();
                        store::testing::generate(path.clone(), line, kind, mock)
                    }),
            );
        }
    }
    if source_open() && target.context().has_selection {
        use open_deveco_core::ai::Task;
        for (key, task) in [
            ("ai.explain", Task::Explain),
            ("ai.fix", Task::Fix),
            ("ai.tests", Task::Tests),
        ] {
            items.push(MenuItem::new(nsh_core::t!(key)).on_select(move || {
                editor.focused();
                store::ai::prepare(task, None);
            }));
        }
    }
    if items.is_empty() && actions.is_empty() {
        return;
    }
    let locale = store::ui_language().tag();
    items.extend(actions.into_iter().map(|a| {
        MenuItem::new(a.command.localized_title(locale))
            .disabled(!a.enabled)
            .on_select(move || dispatch("editor.context", &Target::Editor(editor), &a.command.id))
    }));
    drop(popup_menu_at(items, point(event.x, event.y)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_selection_accepts_backwards_and_multiline_but_not_half_surrogates() {
        let text = "甲🙂\r\n字a";
        let backwards = EditorSelection::new(EditorPosition::new(1, 1), EditorPosition::new(0, 1));
        let range = selection_range(backwards);
        let selection =
            &text[byte_at(text, range.start).unwrap()..byte_at(text, range.end).unwrap()];
        assert_eq!(selection, "🙂\r\n字");
        assert_eq!(byte_at(text, EditorPosition::new(0, 2)), None);
        assert_eq!(byte_at(text, EditorPosition::new(1, 2)), Some(text.len()));
        assert_eq!(byte_at(text, EditorPosition::new(2, 0)), None);
    }
}
