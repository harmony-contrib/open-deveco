//! Only the host owns editor handles and ranges. A guest can request a
//! replacement of the original selection, never pick its own write target.
use std::{path::PathBuf, rc::Rc};

use nsh_base::editor::{
    Editor, EditorApi, EditorCommand, EditorContextMenuEvent, EditorDecoration, EditorEdit,
    EditorPosition, EditorRange, EditorSelection,
};
use nsh_core::element::StyleRefinement;
use nsh_core::prelude::*;
use open_deveco_core::plugin::{Context, ContextValue, Request};

use crate::controls::{FloatingMenuItem, command_shortcut_label, show_floating_context_menu};
use crate::icons::Lucide;
use crate::{highlighter, store, theme};

use super::controller::catalog;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum EditorTarget {
    #[default]
    Primary,
    Split,
    Group(crate::store::GroupId),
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
struct Editors(std::collections::HashMap<crate::store::GroupId, EditorState>);

impl EditorTarget {
    pub(crate) fn from_group(group: crate::store::GroupId) -> Self {
        match group.index() {
            0 => Self::Primary,
            1 => Self::Split,
            _ => Self::Group(group),
        }
    }
    pub(crate) fn group(self) -> crate::store::GroupId {
        match self {
            Self::Primary => crate::store::GroupId::PRIMARY,
            Self::Split => crate::store::GroupId::SPLIT,
            Self::Group(group) => group,
        }
    }
    // Group selection is also the command target while a toolbar, popup or
    // search field owns keyboard focus. Do not keep a second focus flag.
    pub(crate) fn active() -> Self {
        Self::from_group(store::focused_group())
    }
    pub(crate) fn split(self) -> crate::store::GroupId {
        self.group()
    }
    pub(crate) fn locked(self) -> bool {
        store::format::locked(self.group())
    }
    pub(crate) fn visible(self) -> bool {
        let group = self.group();
        store::pane_path(group).is_some_and(|p| store::format::is_text(&p))
            && !crate::editor::covered(group)
            && (!group.is_primary()
                || (!super::custom_editor::is_open() && !crate::editor::manifest::opened()))
    }
    pub(crate) fn mount(self) -> ComponentRef<Editor> {
        let handle = component_ref::<Editor>();
        let group = self.group();
        let mut restore_focus = false;
        crate::projects::local::<Editors>().update(|editors| {
            let state = editors.0.entry(group).or_default();
            if state.handle.is_some()
                && store::focused_group() == group
                && !matches!(
                    crate::controls::viewport::InputFocus::current(),
                    crate::controls::viewport::InputFocus::Field(_)
                )
            {
                restore_focus = true;
            }
            state.handle = Some(handle);
            state.has_selection = false;
            state.revision += 1;
        });
        if restore_focus {
            let target = Self::from_group(group);
            crate::projects::after_render(move || {
                if store::focused_group() == group {
                    target.focus_source();
                }
            });
        }
        handle
    }

    pub(crate) fn focus_source(self) {
        if self.visible()
            && let Some((_, api)) = self.api()
        {
            api.focus();
        }
    }

    pub(crate) fn focused(self) {
        store::focus_group(self.group());
    }

    pub(crate) fn changed(self, selections: Option<&[EditorSelection]>) {
        let group = self.group();
        crate::projects::local::<Editors>().update(|editors| {
            let state = editors.0.entry(group).or_default();
            state.revision += 1;
            if let Some(selections) = selections {
                state.has_selection = selections.last().is_some_and(|s| s.anchor != s.head);
            }
        });
    }

    pub(crate) fn index(self) -> Option<usize> {
        store::pane_file_index(self.group())
    }

    pub(crate) fn api(self) -> Option<(u64, Rc<EditorApi>)> {
        let group = self.group();
        crate::projects::local::<Editors>().with_untracked(|editors| {
            let editor = editors.0.get(&group)?;
            Some((editor.revision, editor.handle?.api()?))
        })
    }

    pub(crate) fn syntax(
        self,
        content: Memo<SharedString>,
        viewport: Signal<(u32, u32)>,
    ) -> Memo<Vec<EditorDecoration>> {
        // Isolate the language from unrelated cursor updates in IdeState.
        let language = computed(move || store::pane_language(self.group()));
        let typography = crate::editor::typography::editor_typography();
        computed(move || {
            let snapshot = catalog();
            if !highlighter::has_tints(&language.get())
                && (!theme::use_plugin_syntax(snapshot.active_theme.as_deref())
                    || theme::active_plugin_theme(&snapshot)
                        .is_none_or(|t| t.syntax.is_empty() && t.syntax_styles.is_empty()))
            {
                return Vec::new();
            }
            let spans =
                highlighter::syntax_colors(snapshot.generation, &language.get(), &content.get());
            let bold = typography.get().1;
            let repeats = crate::editor::typography::weight_refresh_repeats(bold);
            let mut out = Vec::new();
            for &(range, color) in visible_colors(&spans, || viewport.get()) {
                let decoration = syntax_decoration_with_weight(range, color, bold);
                let copies = if color.bold { 1 + repeats } else { 1 };
                for _ in 0..copies {
                    out.push(decoration.clone());
                }
            }
            out
        })
    }
}

pub(crate) fn syntax_decoration(
    range: EditorRange,
    color: highlighter::SyntaxStyle,
) -> EditorDecoration {
    syntax_decoration_with_weight(range, color, crate::editor::typography::bold_font_weight())
}

pub(crate) fn syntax_decoration_with_weight(
    range: EditorRange,
    color: highlighter::SyntaxStyle,
    bold_weight: FontWeight,
) -> EditorDecoration {
    let mut decoration = EditorDecoration::default();
    decoration.range = range;
    let mut style = StyleRefinement::default().text_color(color.color);
    if let Some(bg) = color.background {
        style = style.bg(bg);
    }
    if color.bold {
        style = style.font_weight(bold_weight);
    }
    if color.italic {
        style = style.italic();
    }
    if color.underline {
        style = style.underline();
    }
    if let Some((effect, tint)) = color.effect {
        style = highlighter::apply_todo_effect(style, effect, tint);
    }
    if let Some(stripe) = color.stripe {
        let mut mark = nsh_base::editor::EditorOverviewRulerMark::default();
        mark.lane = nsh_base::editor::EditorOverviewRulerLane::Right;
        mark.style = Some(StyleRefinement::default().bg(stripe).into());
        decoration.overview_ruler = Some(mark);
    }
    decoration.style = Some(style.into());
    decoration
}

// Small documents never subscribe to scrolling. For larger ones materialize
// only the decorations intersecting the buffered viewport.
fn visible_colors<T>(
    spans: &[(EditorRange, T)],
    viewport: impl FnOnce() -> (u32, u32),
) -> &[(EditorRange, T)] {
    if spans.len() <= 512 {
        return spans;
    }
    let (first, last) = viewport();
    let start = spans.partition_point(|(range, _)| range.end.line < first);
    let end = spans.partition_point(|(range, _)| range.start.line <= last);
    &spans[start..end]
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
        crate::editor::advance(&mut cursor, &text[index..index + ch.len_utf8()]);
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
        if !self.target.visible() || self.target.locked() {
            return None;
        }
        let (revision, api) = self.target.api()?;
        let file = store::plugin_file(self.target.index()?)?;
        if self.revision != revision
            || file.full_path != self.path
            || store::format::display(file.content?) != self.original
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
        Self::Editor(EditorTarget::active())
    }

    pub(super) fn context(&self) -> Context {
        let (name, is_dir, selected, editable) = match self {
            Self::Editor(editor) => {
                let file = editor.index().and_then(store::plugin_file);
                let selected = crate::projects::local::<Editors>()
                    .with(|e| e.0.get(&editor.group()).is_some_and(|s| s.has_selection));
                let open = file.is_some();
                let primary = editor.group().is_primary();
                (
                    file.map(|f| f.display_name).unwrap_or_default(),
                    false,
                    selected && open && editor.visible(),
                    open && !editor.locked() && !(primary && super::custom_editor::read_only()),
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
        let mut settings = std::collections::BTreeMap::new();
        store::editor_pref(|preferences| {
            settings.insert(
                "formatOnSave".into(),
                ContextValue::Bool(preferences.format_on_save),
            );
            settings.insert("wrap".into(), ContextValue::Bool(preferences.wrap));
            settings.insert(
                "inlayHints".into(),
                ContextValue::Bool(preferences.inlay_hints),
            );
            settings.insert(
                "spellEnabled".into(),
                ContextValue::Bool(preferences.spell_enabled),
            );
        });
        settings.insert(
            "showExcluded".into(),
            ContextValue::Bool(crate::store::tree_view::show_excluded()),
        );
        settings.insert(
            "singleClickOpen".into(),
            ContextValue::Bool(crate::store::tree_view::single_click_open()),
        );
        settings.insert(
            "ui.language".into(),
            ContextValue::String(store::ui_language().tag().to_owned()),
        );
        let os_name = match os() {
            nsh_core::platform::Os::MacOs => "macos",
            nsh_core::platform::Os::Windows => "windows",
            nsh_core::platform::Os::Linux => "linux",
            nsh_core::platform::Os::Android => "android",
            nsh_core::platform::Os::Ios => "ios",
            nsh_core::platform::Os::Web => "web",
        };
        let debug_phase = store::debug_phase();
        let workspace_open = store::current_screen() == crate::store::AppScreen::Workspace;
        Context {
            language,
            filename: name.to_string(),
            editor_view: String::new(),
            has_selection: selected,
            is_dir,
            read_only: !editable,
            workspace_open,
            workspace_has_file: workspace_open && store::active_file_index().is_some(),
            os: os_name.into(),
            debug_active: debug_phase.is_some_and(|phase| !matches!(phase, "stopped" | "failed")),
            debug_paused: debug_phase == Some("paused"),
            build_running: store::build_busy(),
            settings,
            values: super::controller::service().context_values(),
        }
    }

    pub(super) fn capture(&self, request: &mut Request, read_text: bool) -> Option<EditGuard> {
        let Self::Editor(target) = self else {
            return None;
        };
        let (revision, api) = target.api()?;
        let file = store::plugin_file(target.index()?)?;
        let original = store::format::display(file.content?);
        if read_text {
            request.text = original.to_string();
        }
        if !target.visible() {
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
    EditorTarget::active().visible()
}

pub(crate) fn refactor_range() -> Option<open_deveco_core::TextRange> {
    let (_, api) = match Target::focused() {
        Target::Editor(target) => target.api()?,
        _ => return None,
    };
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

fn editor_shortcut(key: &'static str) -> Option<SharedString> {
    let label = command_shortcut_label(key);
    (!label.is_empty()).then_some(label)
}

fn push_divider(items: &mut Vec<FloatingMenuItem>) {
    if !items.is_empty() && !matches!(items.last(), Some(FloatingMenuItem::Divider)) {
        items.push(FloatingMenuItem::divider());
    }
}

fn run_editor_command(editor: EditorTarget, cmd: EditorCommand) {
    editor.focused();
    if let Some((_, api)) = editor.api() {
        api.run(cmd);
        api.focus();
    }
}

fn sync_cursor(pos: EditorPosition) {
    store::set_editor_cursor_pos(pos.line.saturating_add(1), pos.column.saturating_add(1));
}

/// The selected single-line expression, or the identifier under the caret.
pub(crate) fn debug_expression_at(editor: EditorTarget, pos: EditorPosition) -> Option<String> {
    if let Some((_, api)) = editor.api() {
        let selected = api.selected_text();
        let selected = selected.trim();
        if !selected.is_empty() && !selected.contains('\n') {
            return Some(selected.to_owned());
        }
    }
    let file = editor.index().and_then(store::plugin_file)?;
    let content = file.content?;
    store::expression_in_source(content.as_str(), pos.line, pos.column)
}

fn copy_path_floating_submenu(idx: usize, split: crate::store::GroupId) -> FloatingMenuItem {
    let mut items: Vec<_> = [
        ("tab_menu.copy_abs", store::CopyPathKind::Absolute),
        ("tab_menu.copy_rel", store::CopyPathKind::Relative),
        ("tab_menu.copy_name", store::CopyPathKind::FileName),
    ]
    .into_iter()
    .map(|(key, kind)| {
        FloatingMenuItem::action(None, nsh_core::t!(key), None, false, move || {
            store::copy_tab_path(idx, kind)
        })
    })
    .collect();
    items.insert(
        1,
        FloatingMenuItem::action(
            None,
            nsh_core::t!("tab_menu.copy_path_line"),
            None,
            !store::can_copy_path_line(idx, split),
            move || store::copy_path_line(idx, split),
        ),
    );
    FloatingMenuItem::submenu(
        Some(Lucide::Copy),
        nsh_core::t!("tab_menu.copy_path"),
        items,
    )
}

fn open_in_floating_submenu(idx: usize) -> FloatingMenuItem {
    FloatingMenuItem::submenu(
        Some(Lucide::FolderOpen),
        nsh_core::t!("tab_menu.open_in"),
        vec![
            FloatingMenuItem::action(
                Some(Lucide::FolderOpen),
                nsh_core::t!("tab_menu.open_file_manager"),
                None,
                false,
                move || store::open_in_file_manager(idx),
            ),
            FloatingMenuItem::action(
                Some(Lucide::FileText),
                nsh_core::t!("tab_menu.open_system_app"),
                None,
                false,
                move || store::open_in_system_app(idx),
            ),
            FloatingMenuItem::action(
                Some(Lucide::SquareTerminal),
                nsh_core::t!("tab_menu.open_terminal"),
                None,
                false,
                move || store::open_in_terminal(idx),
            ),
        ],
    )
}

fn local_history_floating_submenu(idx: usize) -> FloatingMenuItem {
    FloatingMenuItem::submenu(
        Some(Lucide::RotateCcwClock),
        nsh_core::t!("tab_menu.local_history"),
        vec![
            FloatingMenuItem::action(
                Some(Lucide::RotateCcwClock),
                nsh_core::t!("tab_menu.show_local_history"),
                None,
                false,
                move || store::open_local_history_stub(idx, "show_history"),
            ),
            FloatingMenuItem::action(
                None,
                nsh_core::t!("tab_menu.put_label"),
                None,
                false,
                move || store::open_local_history_stub(idx, "put_label"),
            ),
        ],
    )
}

fn append_code_items(items: &mut Vec<FloatingMenuItem>, pos: EditorPosition, read_only: bool) {
    if !source_open() {
        return;
    }
    push_divider(items);
    items.push(FloatingMenuItem::action(
        Some(Lucide::ArrowUpRight),
        nsh_core::t!("workbench.definition"),
        editor_shortcut("workbench.definition"),
        false,
        move || {
            sync_cursor(pos);
            crate::workbench::definition();
        },
    ));
    items.push(FloatingMenuItem::action(
        Some(Lucide::Search),
        nsh_core::t!("menu.references"),
        editor_shortcut("menu.references"),
        false,
        move || {
            sync_cursor(pos);
            store::find_references_at_cursor();
        },
    ));
    items.push(FloatingMenuItem::submenu(
        Some(Lucide::Compass),
        nsh_core::t!("menu.navigate"),
        crate::app_menu::navigation_floating_actions(true),
    ));

    push_divider(items);
    items.push(FloatingMenuItem::action(
        Some(Lucide::Sparkles),
        nsh_core::t!("modals.code_actions_title"),
        editor_shortcut("modals.code_actions_title"),
        read_only,
        move || {
            sync_cursor(pos);
            store::request_code_actions_at_cursor();
        },
    ));
    items.push(FloatingMenuItem::action(
        Some(Lucide::Pencil),
        nsh_core::t!("modals.rename_symbol_title"),
        editor_shortcut("modals.rename_symbol_title"),
        read_only,
        move || {
            sync_cursor(pos);
            store::begin_rename_symbol_at_cursor();
        },
    ));
    if !read_only && store::source::available() {
        items.push(FloatingMenuItem::submenu(
            None,
            nsh_core::t!("menu.refactor"),
            crate::app_menu::source_floating_actions(false, true),
        ));
        items.push(FloatingMenuItem::submenu(
            None,
            nsh_core::t!("source.generate"),
            crate::app_menu::source_floating_actions(true, true),
        ));
    }

    let at = open_deveco_core::TextPosition {
        line: pos.line,
        column: pos.column,
    };
    if store::cpp::is_cpp() {
        push_divider(items);
        items.push(FloatingMenuItem::action(
            Some(Lucide::FileCode),
            nsh_core::t!("cpp.switch"),
            None,
            false,
            store::cpp::switch,
        ));
        items.push(FloatingMenuItem::action(
            Some(Lucide::Compass),
            nsh_core::t!("cpp.import"),
            None,
            false,
            store::cpp::hierarchy,
        ));
        items.push(FloatingMenuItem::submenu(
            Some(Lucide::Sparkles),
            nsh_core::t!("cpp.generate"),
            store::cpp::ACTIONS
                .into_iter()
                .map(|kind| {
                    FloatingMenuItem::action(
                        None,
                        nsh_core::t!(store::cpp::generate_key(kind)),
                        None,
                        read_only,
                        move || store::cpp::generate_at(kind, at),
                    )
                })
                .collect(),
        ));
        items.push(FloatingMenuItem::submenu(
            Some(Lucide::Wrench),
            nsh_core::t!("cpp.refactor"),
            store::cpp::REFACTORS
                .into_iter()
                .map(|kind| {
                    FloatingMenuItem::action(
                        None,
                        nsh_core::t!(store::cpp::refactor_key(kind)),
                        None,
                        read_only,
                        move || store::cpp::refactor(kind),
                    )
                })
                .collect(),
        ));
    } else if store::cpp::cmake() {
        items.push(FloatingMenuItem::action(
            None,
            nsh_core::t!("cpp.insert"),
            None,
            read_only,
            move || store::cpp::insert_at(at),
        ));
    }
    if store::refactor::available() {
        items.push(FloatingMenuItem::action(
            None,
            nsh_core::t!("refactor.open"),
            None,
            read_only,
            store::refactor::open,
        ));
    }
}

pub(crate) fn editor_menu_at(editor: EditorTarget, pos: EditorPosition, at: Point<Points>) {
    editor.focused();
    let target = Target::Editor(editor);
    let ctx = target.context();
    let plugin_entries = super::commands::floating_entries("editor.context", &target);
    let read_only = ctx.read_only;
    let mut items = Vec::new();

    if editor.index().is_some() {
        items.extend([
            FloatingMenuItem::action(
                Some(Lucide::Scissors),
                nsh_core::t!("context.cut"),
                None,
                read_only,
                move || run_editor_command(editor, EditorCommand::Cut),
            ),
            FloatingMenuItem::action(
                Some(Lucide::Copy),
                nsh_core::t!("context.copy"),
                None,
                false,
                move || run_editor_command(editor, EditorCommand::Copy),
            ),
            FloatingMenuItem::action(
                Some(Lucide::ClipboardPaste),
                nsh_core::t!("context.paste"),
                None,
                read_only,
                move || run_editor_command(editor, EditorCommand::Paste),
            ),
            FloatingMenuItem::action(
                Some(Lucide::SquareCheck),
                nsh_core::t!("context.select_all"),
                None,
                false,
                move || run_editor_command(editor, EditorCommand::SelectAll),
            ),
            FloatingMenuItem::divider(),
            FloatingMenuItem::action(
                Some(Lucide::Undo2),
                nsh_core::t!("context.undo"),
                None,
                read_only,
                move || run_editor_command(editor, EditorCommand::Undo),
            ),
            FloatingMenuItem::action(
                Some(Lucide::Redo2),
                nsh_core::t!("context.redo"),
                None,
                read_only,
                move || run_editor_command(editor, EditorCommand::Redo),
            ),
        ]);
    }

    {
        append_code_items(&mut items, pos, read_only);
    }

    if source_open() {
        push_divider(&mut items);
        items.push(FloatingMenuItem::action(
            Some(Lucide::Search),
            nsh_core::t!("lookup.find"),
            editor_shortcut("lookup.find"),
            false,
            move || {
                editor.focused();
                crate::editor::find::open(false);
            },
        ));
        items.push(FloatingMenuItem::action(
            Some(Lucide::Replace),
            nsh_core::t!("lookup.replace"),
            editor_shortcut("lookup.replace"),
            read_only,
            move || {
                editor.focused();
                crate::editor::find::open(true);
            },
        ));
        items.push(FloatingMenuItem::action(
            Some(Lucide::FolderSearch),
            nsh_core::t!("menu.find_in_files"),
            editor_shortcut("menu.find_in_files"),
            false,
            crate::workspace::find_in_files,
        ));

        push_divider(&mut items);
        {
            items.push(FloatingMenuItem::action(
                Some(Lucide::WandSparkles),
                nsh_core::t!("menu.code_format"),
                editor_shortcut("menu.code_format"),
                read_only,
                store::format_active_file,
            ));
            items.push(FloatingMenuItem::action(
                Some(Lucide::ListFilter),
                nsh_core::t!("vision.optimize"),
                editor_shortcut("vision.optimize"),
                read_only,
                store::optimize_imports,
            ));
        }
        items.push(FloatingMenuItem::action(
            Some(Lucide::BookOpen),
            nsh_core::t!("source.show_api"),
            editor_shortcut("source.show_api"),
            false,
            store::source::reference::open_selection,
        ));
        if let Some(path) = store::active_file_snapshot().map(|(p, _)| p) {
            items.push(FloatingMenuItem::action(
                Some(Lucide::GitCompare),
                nsh_core::t!("compare.with_clipboard"),
                None,
                false,
                move || crate::editor::compare::compare_with_clipboard(path.clone()),
            ));
        }
        items.push(FloatingMenuItem::action(
            Some(Lucide::CodeXml),
            nsh_core::t!("context.toggle_comment"),
            None,
            read_only,
            move || run_editor_command(editor, EditorCommand::ToggleComment),
        ));
    }

    if source_open() {
        push_divider(&mut items);
        items.push(FloatingMenuItem::action(
            Some(Lucide::Play),
            nsh_core::t!("toolbar.run"),
            editor_shortcut("toolbar.run"),
            store::run_output::conflicting_busy(),
            store::trigger_run,
        ));
        items.push(FloatingMenuItem::action(
            Some(Lucide::Bug),
            nsh_core::t!("toolbar.debug"),
            editor_shortcut("toolbar.debug"),
            store::run_output::conflicting_busy()
                || store::debug_active()
                || !store::can_debug_active(),
            store::trigger_debug,
        ));
        items.push(FloatingMenuItem::action(
            Some(Lucide::CircleDot),
            nsh_core::t!("debugger.line"),
            editor_shortcut("debugger.line"),
            false,
            move || store::toggle_breakpoint_at_line(pos.line),
        ));
        items.extend(store::cursor_floating_menu(pos.line));
        if store::can_resume() {
            let expression = debug_expression_at(editor, pos);
            let quick_expression = expression.clone();
            let (menu_x, menu_y) = (at.x.0, at.y.0);
            items.push(FloatingMenuItem::action(
                Some(Lucide::ListPlus),
                nsh_core::t!("debugger.add_to_watches"),
                None,
                expression.is_none(),
                move || {
                    if let Some(expression) = expression.clone() {
                        store::add_watch(expression);
                    }
                },
            ));
            items.push(FloatingMenuItem::action(
                Some(Lucide::Calculator),
                nsh_core::t!("debugger.quick_evaluate"),
                None,
                quick_expression.is_none(),
                move || {
                    if let Some(expression) = quick_expression.clone() {
                        store::quick_evaluate(expression, menu_x, menu_y);
                    }
                },
            ));
            items.push(FloatingMenuItem::action(
                Some(Lucide::ArrowUpRight),
                nsh_core::t!("debugger.jump_to_execution_point"),
                None,
                false,
                || {
                    store::jump_to_execution_point();
                },
            ));
            items.push(FloatingMenuItem::action(
                Some(Lucide::Calculator),
                nsh_core::t!("debugger.evaluate"),
                editor_shortcut("debugger.evaluate"),
                false,
                crate::windows::evaluate::open,
            ));
        }
        items.extend(super::annotations::menu(pos));

        if let Some(file) = editor.index().and_then(store::plugin_file)
            && (file.path.ends_with(".ets") || file.path.ends_with(".ts"))
            && !file.path.ends_with(".test.ets")
            && !file.path.ends_with(".test.ts")
            && store::testing::is_test_source(&file.full_path)
        {
            use open_deveco_core::TestKind::*;
            let line = pos.line.saturating_add(1);
            let source = file.full_path.clone();
            items.push(FloatingMenuItem::action(
                None,
                nsh_core::t!("testing.create_ui"),
                None,
                store::build_busy() || store::debug_active(),
                move || {
                    editor.focused();
                    store::testing::create_ui(source.clone(), line)
                },
            ));
            for (key, kind, mock) in [
                ("testing.create_local", LocalTest, false),
                ("testing.create_instrument", OhosInstrumentTest, false),
                ("testing.create_mock", LocalTest, true),
            ] {
                let path = file.full_path.clone();
                items.push(FloatingMenuItem::action(
                    None,
                    nsh_core::t!(key),
                    None,
                    store::build_busy() || store::debug_active(),
                    move || {
                        editor.focused();
                        store::testing::generate(path.clone(), line, kind, mock)
                    },
                ));
            }
        }
    }

    if let Some(idx) = editor.index() {
        push_divider(&mut items);
        items.push(copy_path_floating_submenu(idx, editor.split()));
        items.push(FloatingMenuItem::action(
            Some(Lucide::RotateCw),
            nsh_core::t!("editor.change_splitter_orientation"),
            editor_shortcut("editor.change_splitter_orientation"),
            !store::can_change_splitter_orientation(),
            move || {
                editor.focused();
                store::change_splitter_orientation();
            },
        ));
        items.push(FloatingMenuItem::action(
            None,
            nsh_core::t!("editor.close_split"),
            editor_shortcut("editor.close_split"),
            store::editor_group_count() <= 1,
            move || {
                editor.focused();
                store::close_split();
            },
        ));
        items.push(FloatingMenuItem::action(
            None,
            nsh_core::t!("editor.close_split_all"),
            editor_shortcut("editor.close_split_all"),
            store::editor_group_count() <= 1,
            move || {
                editor.focused();
                store::close_split_all();
            },
        ));
        items.push(open_in_floating_submenu(idx));
        items.push(local_history_floating_submenu(idx));
        if let Some(vcs_menu) = crate::plugins::vcs::file_floating_menu(idx) {
            items.push(vcs_menu);
        }
    }

    if source_open() {
        push_divider(&mut items);
        items.push(FloatingMenuItem::action(
            Some(Lucide::Sparkles),
            nsh_core::t!("editing.inline_ai"),
            editor_shortcut("editing.inline_ai"),
            store::format::locked(editor.group()),
            move || {
                editor.focused();
                store::ai::edit::begin();
            },
        ));
        items.push(FloatingMenuItem::action(
            Some(Lucide::MessageCircleQuestionMark),
            nsh_core::t!("ai.inline_question"),
            editor_shortcut("ai.inline_question"),
            store::format::locked(editor.group()),
            move || {
                editor.focused();
                store::ai::question::begin();
            },
        ));
    }
    if source_open() && ctx.has_selection {
        use open_deveco_core::ai::Task;
        push_divider(&mut items);
        for (key, task) in [
            ("ai.explain", Task::Explain),
            ("ai.fix", Task::Fix),
            ("ai.tests", Task::Tests),
        ] {
            items.push(FloatingMenuItem::action(
                Some(Lucide::Sparkles),
                nsh_core::t!(key),
                None,
                false,
                move || {
                    editor.focused();
                    store::ai::prepare(task, None);
                },
            ));
        }
    }

    if !plugin_entries.is_empty() {
        push_divider(&mut items);
        items.extend(plugin_entries);
    }

    show_floating_context_menu(at, items);
}

pub(crate) fn editor_menu(editor: EditorTarget, event: &EditorContextMenuEvent) {
    editor_menu_at(editor, event.position, point(event.x, event.y));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntax_decorations_follow_the_visible_lines_of_large_documents() {
        let tint = Hsla::parse_hex("#ABC").unwrap();
        let spans = (0..1024)
            .map(|line| {
                let start = EditorPosition::new(line, 0);
                let end = EditorPosition::new(line, 1);
                (EditorRange::new(start, end), tint)
            })
            .collect::<Vec<_>>();
        assert_eq!(
            visible_colors(&spans[..32], || unreachable!()),
            &spans[..32]
        );
        assert_eq!(visible_colors(&spans, || (899, 955)), &spans[899..956]);
        assert_eq!(visible_colors(&spans, || (1000, 1100)), &spans[1000..]);
    }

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
