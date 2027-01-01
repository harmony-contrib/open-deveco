//! Shared command IDs, availability and key bindings for menus, settings and search.
use crate::editor::editing;
use crate::{
    LanguageOption, plugins,
    services::app_services,
    store::{self, BottomTab, LeftToolTab, RightPanelTab, SettingsPage, SplitDirection},
};
use nsh_base::editor::EditorCommand;
use nsh_core::{keymap::Keystroke, prelude::*};
use open_deveco_core::{BOOKMARK_MNEMONICS, KeymapPreset, KeymapSettings};

use crate::store::source::{
    self,
    navigation::{self, Navigate},
};
use crate::theme::display;
use open_deveco_core::source::ArkAction;
mod keymap;
pub(crate) use keymap::{
    assign_plugin_shortcut, assign_shortcut, quick_menu_entries as keymap_quick_menu_entries,
    recording, settings_page,
};

pub(crate) struct Action {
    pub id: &'static str,
    pub group: &'static str,
    pub enabled: fn() -> bool,
    pub run: fn(),
    deveco: &'static str,
    vscode: &'static str,
}

pub(crate) fn action(id: &'static str) -> &'static Action {
    ACTIONS
        .iter()
        .find(|a| a.id == id)
        .unwrap_or_else(|| panic!("Unknown workbench action {id}"))
}

fn document() -> bool {
    store::active_file_index().is_some() && !crate::editor::covered_active()
}
fn idle() -> bool {
    !store::build_busy()
}
fn can_import_coverage() -> bool {
    store::current_screen() == store::AppScreen::Workspace
        && !store::tool_running()
        && !store::coverage_importing()
}
fn always() -> bool {
    true
}

pub(crate) fn definition() {
    let (line, col) = store::editor_cursor_pos();
    store::lookup_definition_async(line.saturating_sub(1), col.saturating_sub(1), true, |_| {});
}

fn inspection_tab() -> Option<BottomTab> {
    // active_bottom_tab uses the hosting tool when invoked inside its panel.
    let active = store::active_bottom_tab();
    let tabs = [
        BottomTab::Problems,
        BottomTab::ApiChange,
        BottomTab::CodeLinter,
    ];
    if tabs.contains(&active) && active.visible() {
        return Some(active);
    }
    tabs.into_iter().find(|tab| tab.visible())
}

fn hide_inspection() {
    if let Some(tab) = inspection_tab() {
        store::select_bottom_stripe_tab(tab);
    }
}

fn hide_active_tool_shortcut(fallback_inspection: bool) {
    if crate::controls::any_overlay_open() {
        return;
    }
    if store::dock::dock_mounted() || !fallback_inspection {
        if store::dock::can_hide_active_tool() {
            (action("window.hide_active_tool").run)();
        }
    } else if inspection_tab().is_some() {
        (action("inspection.hide").run)();
    }
}

fn run_dock_shortcut(id: &'static str) {
    if crate::controls::any_overlay_open() {
        return;
    }
    let command = action(id);
    if (command.enabled)() {
        (command.run)();
    }
}

fn split(direction: SplitDirection) {
    if let Some(index) = store::active_file_index() {
        store::split_tab(index, direction);
    }
}

fn split_move(direction: SplitDirection) {
    if let Some(index) = store::active_file_index() {
        store::split_and_move_tab(index, store::focused_group(), direction);
    }
}

macro_rules! actions {
    ($($group:literal { $($id:literal, $deveco:literal, $vscode:literal, $enabled:expr, $run:expr;)* })*) => {
        pub(crate) const ACTIONS: &[Action] = &[$($(Action {
            id: $id,
            group: $group,
            deveco: $deveco,
            vscode: $vscode,
            enabled: $enabled,
            run: || {
                ($run)();
                crate::workspace::presentation_assistant::record_action($id);
            },
        },)*)*];
    };
}

// IDs are stable locale keys, independent of the current language.
actions! {
    "menu.navigate" {
        "interaction.recent_tab", "ctrl+tab", "ctrl+tab", document, || store::navigation::cycle_tabs(false);
        "interaction.previous_tab", "ctrl+shift+tab", "ctrl+shift+tab", document, || store::navigation::cycle_tabs(true);
        "cpp.switch", "alt+o", "alt+o", store::cpp::is_cpp, store::cpp::switch;
        "cpp.import", "", "", store::cpp::is_cpp, store::cpp::hierarchy;
        "navigation.back", "alt+left", "alt+left", store::navigation::can_back, store::navigation::back;
        "navigation.forward", "alt+right", "alt+right", store::navigation::can_forward, store::navigation::forward;
        "menu.last_edit", "ctrl+shift+backspace", "", store::navigation::can_last_edit, store::navigation::last_edit;
        "menu.next_edit", "", "", store::navigation::can_next_edit, store::navigation::next_edit;
        "navigation.bar", "alt+home", "alt+home", document, store::breadcrumbs::activate;
        "navigation.goto", "mod+g", "ctrl+g", crate::editor::navigation::can_open, crate::editor::navigation::open;
        "navigation.next_error", "f2", "f8", editing::available, || editing::diagnostic(true);
        "navigation.previous_error", "shift+f2", "shift+f8", editing::available, || editing::diagnostic(false);
        "navigation.mark", "ctrl+f11", "", document, store::navigation::toggle_bookmark;
        "navigation.mark_mnemonic", "ctrl+shift+f11", "", document, store::navigation::open_mnemonic_modal;
        "navigation.next", "", "", store::navigation::has_marks, store::navigation::next_bookmark;
        "navigation.previous", "", "", store::navigation::has_marks, store::navigation::previous_bookmark;
        "navigation.recent_locations", "mod+shift+e", "", always, store::navigation::open_recent_locations;
        "workbench.everywhere", "mod+p", "mod+p", always, plugins::open_everywhere;
        "workbench.commands", "mod+shift+p", "mod+shift+p", always, plugins::open_palette;
        "workbench.goto_file", "", "", always, plugins::open_search_files;
        "workbench.goto_class", "", "", always, plugins::open_search_classes;
        "workbench.goto_text", "", "", always, plugins::open_search_text;
        "workbench.definition", "mod+b", "f12", document, definition;
        "source.implementation", "mod+alt+b", "ctrl+f12", document, || navigation::go(Navigate::Implementation);
        "source.type", "mod+shift+b", "", document, || navigation::go(Navigate::Type);
        "source.super", "mod+u", "", document, || navigation::go(Navigate::Super);
        "source.calls", "ctrl+alt+h", "shift+alt+h", document, || navigation::go(Navigate::Calls);
        "source.types", "ctrl+alt+t", "", document, || navigation::go(Navigate::Types);
        "source.show_api", "alt+a", "", document, source::reference::open_selection;
        "workbench.lite_companion", "", "", ||store::lite_companion().is_some(), store::open_lite_companion;
        "modals.workspace_symbol_title", "ctrl+alt+shift+n", "mod+shift+o", always, store::open_workspace_symbol_modal;
        "menu.references", "alt+f7", "shift+f12", document, store::find_references_at_cursor;
        "explorer.locate_file", "alt+f1", "", document, store::locate_active_file;
        "source.quick_doc", "f1", "f1", document, store::open_quick_documentation;
        "menu.file_structure", "mod+f12", "", document, store::structure::open_popup;
        "source.quick_def", "alt+space", "alt+space", document, store::open_quick_definition;
        "source.type_info", "ctrl+shift+p", "ctrl+shift+p", always, store::type_info_shortcut;
        "source.parameter_info", "mod+p", "mod+p", always, store::parameter_info_shortcut;
    }
    "layouts.title" {
        "layouts.default", "", "", always, store::layouts::reset;
        "layouts.restore", "shift+f12", "", always, store::layouts::restore;
        "layouts.save_as", "", "", always, crate::windows::layouts::open;
    }
    "menu.file" {
        "menu.new_project", "", "", always, store::open_new_project_modal;
        "menu.open_project", "mod+o", "mod+o", always, store::open_project_dialog;
        "explorer.new_scratch", "mod+shift+n", "mod+shift+n", || store::current_screen() == store::AppScreen::Workspace, store::scratch::open_create;
        "menu.save_file", "mod+s", "mod+s", || document() || crate::editor::compare::can_save(), crate::editor::compare::save_active_or_source;
        "editor.reopen_tab", "mod+shift+t", "mod+shift+t", store::can_reopen_tab, store::reopen_tab;
        "editor.close_tab", "ctrl+f4", "mod+w", || store::active_file_index().is_some() || crate::editor::covered_active(), store::close_active_tab;
        "menu.back_welcome", "", "", always, store::back_to_welcome;
        "menu.settings", "ctrl+alt+s", "mod+,", always, store::open_preferences;
        "menu.power_save", "", "", always, store::toggle_power_save_mode;
    }
    "menu.edit" {
        "editing.expand", "ctrl+w", "shift+alt+right", editing::available, || editing::expand(true);
        "editing.shrink", "ctrl+shift+w", "shift+alt+left", editing::available, || editing::expand(false);
        "navigation.next_match", "alt+j", "mod+d", editing::available, crate::editor::navigation::select_next;
        "editing.duplicate", "mod+d", "shift+alt+down", editing::writable, editing::duplicate;
        "editing.duplicate_up", "", "shift+alt+up", editing::writable, || editing::run(EditorCommand::DuplicateLinesUp);
        "editing.delete", "ctrl+y", "mod+shift+k", editing::writable, || editing::run(EditorCommand::DeleteLine);
        "editing.join", "mod+shift+j", "", editing::writable, || editing::run(EditorCommand::JoinLines);
        "editing.add_caret_above", "mod+alt+up", "mod+alt+up", editing::available, || editing::run(EditorCommand::AddCaretAbove);
        "editing.add_caret_below", "mod+alt+down", "mod+alt+down", editing::available, || editing::run(EditorCommand::AddCaretBelow);
        "editing.select_all_occurrences", "ctrl+alt+shift+j", "mod+shift+l", editing::available, || editing::run(EditorCommand::SelectAllOccurrences);
        "editing.select_previous_occurrence", "alt+shift+j", "", editing::available, || editing::run(EditorCommand::SelectPreviousOccurrence);
        "editing.split_selection", "shift+alt+i", "shift+alt+i", editing::available, || editing::run(EditorCommand::SplitSelectionIntoLines);
        "editing.toggle_case", "alt+shift+u", "alt+shift+u", editing::writable, editing::toggle_case;
        "editing.uppercase", "", "", editing::writable, || editing::run(EditorCommand::TransformToUppercase);
        "editing.lowercase", "", "", editing::writable, || editing::run(EditorCommand::TransformToLowercase);
        "editing.title_case", "", "", editing::writable, || editing::run(EditorCommand::TransformToTitleCase);
        "editing.sort_ascending", "", "", editing::writable, || editing::run(EditorCommand::SortLinesAscending);
        "editing.sort_descending", "", "", editing::writable, || editing::run(EditorCommand::SortLinesDescending);
        "editing.trim_whitespace", "", "", editing::writable, || editing::run(EditorCommand::TrimTrailingWhitespace);
        "editing.match_bracket", "mod+shift+\\", "mod+shift+\\", editing::available, || editing::run(EditorCommand::MoveToMatchingBracket);
        "editing.code_block_start", "mod+alt+[", "mod+alt+[", editing::available, editing::code_block_start;
        "editing.code_block_end", "mod+alt+]", "mod+alt+]", editing::available, editing::code_block_end;
        "editing.subword_left", "ctrl+alt+left", "ctrl+alt+left", editing::available, || editing::run(EditorCommand::MoveSubwordLeft);
        "editing.subword_right", "ctrl+alt+right", "ctrl+alt+right", editing::available, || editing::run(EditorCommand::MoveSubwordRight);
        "editing.fold", "mod+-", "ctrl+shift+[", editing::available, || editing::run(EditorCommand::Fold);
        "editing.unfold", "mod+=", "ctrl+shift+]", editing::available, || editing::run(EditorCommand::Unfold);
        "editing.fold_recursive", "alt+shift+-", "", editing::available, || editing::run(EditorCommand::FoldRecursive);
        "editing.unfold_recursive", "alt+shift+=", "", editing::available, || editing::run(EditorCommand::UnfoldRecursive);
        "editing.fold_all", "mod+shift+-", "", editing::available, || editing::run(EditorCommand::FoldAll);
        "editing.unfold_all", "mod+shift+=", "", editing::available, || editing::run(EditorCommand::UnfoldAll);
        "editing.fold_selection", "alt+shift+[", "", editing::available, || editing::run(EditorCommand::FoldSelection);
        "editing.fold_doc_comments", "", "", editing::available, || editing::fold_comments(true);
        "editing.unfold_doc_comments", "", "", editing::available, || editing::fold_comments(false);
        "editing.fold_level_1", "alt+shift+1", "", editing::available, || editing::fold_level(1);
        "editing.fold_level_2", "alt+shift+2", "", editing::available, || editing::fold_level(2);
        "editing.fold_level_3", "alt+shift+3", "", editing::available, || editing::fold_level(3);
        "editing.fold_level_4", "alt+shift+4", "", editing::available, || editing::fold_level(4);
        "editing.fold_level_5", "alt+shift+5", "", editing::available, || editing::fold_level(5);
        "editing.expand_level_1", "ctrl+alt+shift+1", "", editing::available, || editing::expand_level(1);
        "editing.expand_level_2", "ctrl+alt+shift+2", "", editing::available, || editing::expand_level(2);
        "editing.expand_level_3", "ctrl+alt+shift+3", "", editing::available, || editing::expand_level(3);
        "editing.expand_level_4", "ctrl+alt+shift+4", "", editing::available, || editing::expand_level(4);
        "editing.expand_level_5", "ctrl+alt+shift+5", "", editing::available, || editing::expand_level(5);
        "menu.column_selection", "mod+shift+8", "", editing::available, store::toggle_column_selection_mode;
        "lookup.find", "mod+f", "mod+f", document, || crate::editor::find::open(false);
        "lookup.replace", "mod+r", "ctrl+h", document, || crate::editor::find::open(true);
        "menu.find_in_files", "mod+shift+f", "mod+shift+f", always, crate::workspace::find_in_files;
        "lookup.files", "mod+shift+r", "mod+shift+h", always, crate::workspace::replace_in_files;
        "compare.files", "", "", always, crate::editor::compare::compare_two_files_dialog;
        "compare.directories", "", "", always, crate::editor::compare::compare_directories_dialog;
    }
    "menu.refactor" {
        "source.this", "ctrl+t", "", source::available, || source::picker(false);
        "source.generate", "mod+n", "", source::available, || source::picker(true);
        "refactor_tools.inline", "mod+alt+n", "", source::available, || source::start(ArkAction::Inline);
        "refactor_tools.delete", "alt+delete", "", source::available, || source::start(ArkAction::SafeDelete);
        "refactor_tools.signature", "mod+f6", "", source::available, || source::start(ArkAction::ChangeSignature);
        "refactor_tools.move_symbol", "", "", source::available, || source::start(ArkAction::MoveSymbol);
        "refactor_tools.override", "ctrl+o", "", source::available, || source::start(ArkAction::Override);
        "refactor_tools.surround", "alt+shift+t", "", source::available, || source::start(ArkAction::Surround);
        "source.move", "f6", "", source::available, source::move_active;
        "source.undo", "", "", source::can_undo, source::undo;
        "source.variable", "mod+alt+v", "", source::available, || source::start(ArkAction::Variable);
        "source.constant", "mod+alt+c", "", source::available, || source::start(ArkAction::Constant);
        "source.method", "mod+alt+m", "", source::available, || source::start(ArkAction::Method);
        "source.builder", "", "", source::available, || source::start(ArkAction::Builder);
        "source.component", "", "", source::available, || source::start(ArkAction::Component);
        "source.resource", "", "", source::available, || source::start(ArkAction::Resource);
    }
    "menu.tools" {
        "source.docs", "", "", always, source::reference::open_export;
        "source.api", "", "", || store::current_screen() == store::AppScreen::Workspace, source::reference::open;
    }
    "menu.code" {
        "editing.inline_ai", "mod+i", "mod+i", editing::writable, store::ai::edit::begin;
        "ai.inline_question", "mod+shift+i", "mod+shift+i", editing::writable, store::ai::question::begin;
        "editing.complete", "ctrl+space", "ctrl+space", editing::writable, || editing::run(EditorCommand::ShowCompletions);
        "editing.insert_live_template", "mod+j", "", editing::writable, || crate::editor::templates::open_catalog(false);
        "editing.surround_live_template", "mod+alt+j", "", editing::writable, || crate::editor::templates::open_catalog(true);
        "editing.complete_statement", "ctrl+shift+enter", "ctrl+shift+enter", editing::writable, editing::complete_statement;
        "editing.line_comment", "mod+/", "mod+/", editing::writable, || editing::run(EditorCommand::ToggleComment);
        "editing.block_comment", "mod+shift+/", "shift+alt+a", editing::writable, || editing::run(EditorCommand::ToggleBlockComment);
        "editing.move_down", "shift+alt+down", "alt+down", editing::writable, || editing::run(EditorCommand::MoveLinesDown);
        "editing.move_up", "shift+alt+up", "alt+up", editing::writable, || editing::run(EditorCommand::MoveLinesUp);
        "cpp.insert", "", "", store::cpp::cmake, store::cpp::insert;
        "cpp.constructor", "", "", store::cpp::is_cpp, || store::cpp::generate(open_deveco_core::cpp::Generate::Constructor);
        "cpp.getter", "", "", store::cpp::is_cpp, || store::cpp::generate(open_deveco_core::cpp::Generate::Getter);
        "cpp.setter", "", "", store::cpp::is_cpp, || store::cpp::generate(open_deveco_core::cpp::Generate::Setter);
        "cpp.both", "", "", store::cpp::is_cpp, || store::cpp::generate(open_deveco_core::cpp::Generate::GetterSetter);
        "cpp.copy_move", "", "", store::cpp::is_cpp, || store::cpp::generate(open_deveco_core::cpp::Generate::CopyMove);
        "cpp.napi", "", "", store::cpp::is_cpp, || store::cpp::generate(open_deveco_core::cpp::Generate::NapiBinding);
        "cpp.define_inline", "", "", store::cpp::is_cpp, || store::cpp::refactor(open_deveco_core::cpp::RefactorKind::DefineInline);
        "cpp.define_outline", "ctrl+alt+shift+o", "", store::cpp::is_cpp, || store::cpp::refactor(open_deveco_core::cpp::RefactorKind::DefineOutline);
        "cpp.expand_auto", "", "", store::cpp::is_cpp, || store::cpp::refactor(open_deveco_core::cpp::RefactorKind::ExpandAuto);
        "cpp.extract_variable", "ctrl+alt+shift+v", "", store::cpp::is_cpp, || store::cpp::refactor(open_deveco_core::cpp::RefactorKind::ExtractVariable);
        "cpp.inline", "ctrl+alt+shift+i", "", store::cpp::is_cpp, || store::cpp::refactor(open_deveco_core::cpp::RefactorKind::Inline);
        "cpp.extract_define", "ctrl+alt+shift+d", "", store::cpp::is_cpp, || store::cpp::refactor(open_deveco_core::cpp::RefactorKind::ExtractDefine);
        "cpp.swap_branches", "", "", store::cpp::is_cpp, || store::cpp::refactor(open_deveco_core::cpp::RefactorKind::SwapIfBranches);
        "cpp.convert_raw_string", "", "", store::cpp::is_cpp, || store::cpp::refactor(open_deveco_core::cpp::RefactorKind::ConvertRawString);
        "cpp.add_using", "", "", store::cpp::is_cpp, || store::cpp::refactor(open_deveco_core::cpp::RefactorKind::AddUsing);
        "cpp.remove_using", "", "", store::cpp::is_cpp, || store::cpp::refactor(open_deveco_core::cpp::RefactorKind::RemoveUsing);
        "menu.code_format", "ctrl+alt+l", "shift+alt+f", document, store::format_active_file;
        "menu.reformat_file", "ctrl+alt+shift+l", "", document, crate::modals::reformat::open;
        "vision.optimize", "ctrl+alt+o", "shift+alt+o", document, store::optimize_imports;
        "menu.code_lint", "", "", document, store::trigger_lint;
        "inspection.full", "", "", always, store::inspection::linter::full;
        "inspection.incremental", "", "", store::inspection::linter::git_available, store::inspection::linter::incremental;
        "inspection.generate", "", "", always, store::inspection::linter::generate;
        "inspection.import", "", "", always, store::inspection::linter::import;
        "inspection.inspect", "", "", always, store::inspection::start;
        "inspection.fix", "", "", document, store::inspection::fix_current;
        "modals.code_actions_title", "alt+enter", "mod+.", document, store::request_code_actions_at_cursor;
        "modals.rename_symbol_title", "shift+f6", "f2", document, store::begin_rename_symbol_at_cursor;
    }
    "menu.window" {
        "window.group_tabs", "", "", store::dock::can_group_active_tabs, store::dock::toggle_active_tabs_grouped;
        "window.resize_left", "ctrl+alt+shift+left", "ctrl+alt+shift+left", || store::dock::can_resize_active(store::dock::ResizeDirection::Left), || store::dock::resize_active(store::dock::ResizeDirection::Left);
        "window.resize_right", "ctrl+alt+shift+right", "ctrl+alt+shift+right", || store::dock::can_resize_active(store::dock::ResizeDirection::Right), || store::dock::resize_active(store::dock::ResizeDirection::Right);
        "window.resize_up", "ctrl+alt+shift+up", "ctrl+alt+shift+up", || store::dock::can_resize_active(store::dock::ResizeDirection::Up), || store::dock::resize_active(store::dock::ResizeDirection::Up);
        "window.resize_down", "ctrl+alt+shift+down", "ctrl+alt+shift+down", || store::dock::can_resize_active(store::dock::ResizeDirection::Down), || store::dock::resize_active(store::dock::ResizeDirection::Down);
        "editor.stretch_left", "ctrl+alt+shift+left", "ctrl+alt+shift+left", || store::can_stretch_focused(store::StretchDirection::Left), || { store::stretch_focused(store::StretchDirection::Left); };
        "editor.stretch_right", "ctrl+alt+shift+right", "ctrl+alt+shift+right", || store::can_stretch_focused(store::StretchDirection::Right), || { store::stretch_focused(store::StretchDirection::Right); };
        "editor.stretch_top", "ctrl+alt+shift+up", "ctrl+alt+shift+up", || store::can_stretch_focused(store::StretchDirection::Top), || { store::stretch_focused(store::StretchDirection::Top); };
        "editor.stretch_bottom", "ctrl+alt+shift+down", "ctrl+alt+shift+down", || store::can_stretch_focused(store::StretchDirection::Bottom), || { store::stretch_focused(store::StretchDirection::Bottom); };
        "window.maximize_tool", "mod+shift+'", "", store::dock::can_maximize_active_tool, store::dock::toggle_maximize_active_tool;
        "window.select_next_tab", "mod+shift+]", "", store::dock::can_select_active_tabs, store::dock::select_next_active_tab;
        "window.select_previous_tab", "mod+shift+[", "", store::dock::can_select_active_tabs, store::dock::select_previous_active_tab;
        "window.close_active_tab", "ctrl+shift+f4", "", store::dock::can_close_active_tab, store::dock::close_active_tab;
        "window.close_other_tabs", "", "", store::dock::can_close_other_tabs, store::dock::close_other_tabs;
        "window.close_all_tabs", "", "", store::dock::can_close_all_tabs, store::dock::close_all_tabs;
        "window.hide_active_tool", "shift+escape", "", store::dock::can_hide_active_tool, store::dock::hide_active_tool;
        "window.hide_side_tools", "", "", store::dock::can_hide_side_tools, store::dock::hide_side_tools;
        "window.hide_all_tools", "mod+shift+f12", "mod+shift+f12", store::dock::can_hide_or_restore_all_tools, store::dock::toggle_all_tools;
        "window.jump_to_last_tool", "f12", "", store::dock::can_jump_to_last_tool, store::dock::jump_to_last_tool;
        "window.move_to_left_top", "", "", || store::dock::can_move_active_to(store::dock::Slot::LeftTop), || store::dock::move_active_to(store::dock::Slot::LeftTop);
        "window.move_to_left_bottom", "", "", || store::dock::can_move_active_to(store::dock::Slot::LeftBottom), || store::dock::move_active_to(store::dock::Slot::LeftBottom);
        "window.move_to_bottom_left", "", "", || store::dock::can_move_active_to(store::dock::Slot::BottomLeft), || store::dock::move_active_to(store::dock::Slot::BottomLeft);
        "window.move_to_bottom_right", "", "", || store::dock::can_move_active_to(store::dock::Slot::BottomRight), || store::dock::move_active_to(store::dock::Slot::BottomRight);
        "window.move_to_right_bottom", "", "", || store::dock::can_move_active_to(store::dock::Slot::RightBottom), || store::dock::move_active_to(store::dock::Slot::RightBottom);
        "window.move_to_right_top", "", "", || store::dock::can_move_active_to(store::dock::Slot::RightTop), || store::dock::move_active_to(store::dock::Slot::RightTop);
    }
    "menu.view" {
        "appearance.zoom_in", "ctrl+alt+=", "ctrl+alt+=", || display::can_step(1), || display::step(1);
        "appearance.zoom_out", "ctrl+alt+-", "ctrl+alt+-", || display::can_step(-1), || display::step(-1);
        "appearance.zoom_reset", "ctrl+alt+0", "ctrl+alt+0", || display::can_step(0), || display::step(0);
        "appearance.ui_font", "", "", always, store::open_preferences;
        "navigation.recent_files", "mod+e", "", always, store::navigation::open_recent_files;
        "navigation.recent_changed_files", "", "", always, store::navigation::open_recent_changed_files;
        "appearance.presentation_mode", "mod+alt+shift+p", "mod+alt+shift+p", || store::current_screen() == store::AppScreen::Workspace, store::toggle_presentation_mode;
        "appearance.zen_mode", "mod+alt+shift+z", "mod+alt+shift+z", || store::current_screen() == store::AppScreen::Workspace, store::toggle_zen_mode;
        "appearance.compact_mode", "", "", || store::current_screen() == store::AppScreen::Workspace, store::toggle_compact_mode;
        "appearance.presentation_assistant", "", "", || store::current_screen() == store::AppScreen::Workspace, store::toggle_presentation_assistant;
        "menu.status_bar", "", "", || !store::distraction_free_layout(), store::toggle_status_bar;
        "menu.tool_window_bars", "", "", || !store::distraction_free_layout(), store::toggle_tool_window_bars;
        "menu.toolbar", "", "", || !store::distraction_free_layout(), store::toggle_toolbar;
        "editor.soft_wrap", "", "alt+z", editing::available, store::toggle_soft_wrap;
        "editor.toggle_whitespaces", "", "", editing::available, store::toggle_whitespaces;
        "editor.toggle_indent_guides", "", "", editing::available, store::toggle_indent_guides;
        "editor.toggle_active_line", "", "", editing::available, store::toggle_active_line;
        "editor.toggle_line_numbers", "", "", editing::available, store::toggle_line_numbers;
        "editor.toggle_rulers", "", "", editing::available, store::toggle_rulers;
        "editor.toggle_sticky_lines", "", "", editing::available, store::toggle_sticky_lines;
        "editor.toggle_scroll_beyond", "", "", editing::available, store::toggle_scroll_beyond_last_line;
        "editor.toggle_ligatures", "", "", editing::available, store::toggle_ligatures;
        "editor.increase_font_size", "", "", || editing::available() && store::presentation_controls().increase, || store::zoom_pane(store::focused_group(), 1);
        "editor.decrease_font_size", "", "", || editing::available() && store::presentation_controls().decrease, || store::zoom_pane(store::focused_group(), -1);
        "editor.reset_font_size", "", "", || editing::available() && store::presentation_controls().reset, store::reset_font_size;
        "editor.previous_splitter", "mod+alt+left", "mod+alt+left", store::can_cycle_groups, store::focus_previous_group;
        "editor.next_splitter", "mod+alt+right", "mod+alt+right", store::can_cycle_groups, store::focus_next_group;
        "tabs.project", "alt+1", "mod+shift+e", always, || store::select_left_stripe_tab(LeftToolTab::Project);
        "tabs.bookmarks", "mod+2", "", always, || store::select_left_stripe_tab(LeftToolTab::Bookmarks);
        "tabs.terminal", "alt+f12", "ctrl+`", always, || store::select_bottom_stripe_tab(BottomTab::Terminal);
        "tabs.structure", "alt+7", "", always, || store::select_left_stripe_tab(LeftToolTab::Structure);
        "tabs.resource", "", "", always, || store::select_left_stripe_tab(LeftToolTab::Resource);
        "tabs.search", "mod+3", "", always, crate::panels::search::toggle_or_focus_panel;
        "tabs.ohpm_index", "", "", always, || store::select_left_stripe_tab(LeftToolTab::OhpmIndex);
        "programming_agent.title", "alt+3", "", always, || store::select_left_stripe_tab(LeftToolTab::ProgrammingAgent);
        "tabs.build", "", "", always, || store::select_bottom_stripe_tab(BottomTab::BuildOutput);
        "tabs.run", "alt+4", "", always, ||store::select_bottom_stripe_tab(BottomTab::Run);
        "tabs.debug", "alt+5", "mod+shift+d", always, || store::select_bottom_stripe_tab(BottomTab::Debug);
        "tabs.hilog", "", "", always, || store::select_bottom_stripe_tab(BottomTab::HiLog);
        "panels.preview_logs", "alt+8", "alt+8", always, || store::select_bottom_stripe_tab(BottomTab::PreviewerLog);
        "testing.title", "", "", always, || store::select_bottom_stripe_tab(BottomTab::Tests);
        "tabs.references", "", "", always, || store::select_bottom_stripe_tab(BottomTab::References);
        "tabs.notifications", "", "", always, || store::select_right_stripe_tab(RightPanelTab::Notifications);
        "ai.title", "", "", always, || store::select_right_stripe_tab(RightPanelTab::Assistant);
        "ai.skills", "ctrl+alt+shift+k", "ctrl+alt+shift+k", always, || store::ai::open(store::ai::Page::Skills);
        "application_agent.title", "", "", always, || store::select_right_stripe_tab(RightPanelTab::ApplicationAgent);
        "ui_generation.title", "", "", always, || store::select_bottom_stripe_tab(BottomTab::UiGeneration);
        "hvigor.title", "", "", always, || store::select_right_stripe_tab(RightPanelTab::Hvigor);
        "tabs.previewer", "", "", always, || store::select_right_stripe_tab(RightPanelTab::Previewer);
        "tabs.graphics_profiler", "", "", always, || store::select_right_stripe_tab(RightPanelTab::GraphicsProfiler);
        "tabs.simulator", "", "", always, || store::select_right_stripe_tab(RightPanelTab::Simulator);
        "tabs.simulator_profiler", "", "", always, || store::select_bottom_stripe_tab(BottomTab::SimulatorProfiler);
        "kit.title", "alt+k", "", always, || store::select_right_stripe_tab(RightPanelTab::Kits);
        "kit.partner", "", "", always, store::kit::open_partners;
        "kit.ohpm", "", "", always, store::open_ohpm_window;
        "sandbox.title", "", "", always, || store::select_right_stripe_tab(RightPanelTab::Database);
        "release.helper", "", "", always, crate::windows::signing::open_rules;
        "tabs.inspector", "", "", always, || store::select_bottom_stripe_tab(BottomTab::Inspector);
        "inspector.bindings_action", "", "", always, crate::panels::inspector::show_bindings;
        "cloud.title", "", "", always, || store::select_left_stripe_tab(LeftToolTab::Cloud);
        "cloud.analyzer", "", "", always, || store::select_bottom_stripe_tab(BottomTab::Operation);
        "cloud.requestor", "", "", always, || store::select_bottom_stripe_tab(BottomTab::Requestor);
        "tabs.profiler", "", "", always, || store::select_bottom_stripe_tab(BottomTab::Profiler);
        "device_tools.files", "", "", always, crate::windows::device::open_files;
        "device_tools.mirror", "", "", always, crate::windows::device::open_mirror;
        "migration.title", "", "", always, store::migration::open;
        "migration.migrate_title", "ctrl+alt+shift+m", "ctrl+alt+shift+m", always, store::migration::open_migrate;
        "maintenance.feedback", "", "", always, crate::maintenance::open_feedback;
        "inspection.hide", "shift+escape", "", || inspection_tab().is_some(), hide_inspection;
        "tabs.problems", "mod+6", "mod+shift+m", always, || store::select_bottom_stripe_tab(BottomTab::Problems);
        "inspection.linter", "", "", always, || store::select_bottom_stripe_tab(BottomTab::CodeLinter);
        "codescanner.config", "", "", always, crate::panels::codescanner::open_config;
        "codescanner.scan", "", "", always, crate::panels::codescanner::scan;
        "codescanner.title", "", "", always, || store::select_bottom_stripe_tab(BottomTab::CodeScanner);
        "workbench.left", "", "mod+b", always, store::toggle_left_sidebar;
        "menu.toggle_bottom_panel", "", "mod+j", always, store::toggle_bottom_panel;
        "menu.toggle_right_panel", "", "", always, store::toggle_right_panel;
        "explorer.refresh", "", "", always, store::refresh_workspace_tree;
        "editor.split_right", "", "mod+\\", || document() && store::can_split_active(), || split(SplitDirection::Right);
        "editor.split_down", "", "", || document() && store::can_split_active(), || split(SplitDirection::Down);
        "editor.split_move_right", "", "", || document() && store::can_split_active(), || split_move(SplitDirection::Right);
        "editor.split_move_down", "", "", || document() && store::can_split_active(), || split_move(SplitDirection::Down);
        "editor.close_split", "", "", || store::editor_group_count() > 1, store::close_split;
        "editor.close_split_all", "", "", || store::editor_group_count() > 1, store::close_split_all;
        "editor.maximize", "", "", store::can_toggle_editor_maximize, store::toggle_editor_maximize;
        "editor.change_splitter_orientation", "mod+alt+\\", "mod+alt+\\", store::can_change_splitter_orientation, store::change_splitter_orientation;
        "vcs.open", "mod+9", "", always, plugins::vcs::graph::toggle;
        "vcs.commit_tab", "mod+k", "", plugins::vcs::commit_available, plugins::vcs::open;
    }
    "menu.build" {
        "menu.generate_interface", "", "", ||idle() && store::active_file_index().is_some_and(store::native::interface_file),
            ||if let Some(i)=store::active_file_index(){store::native::generate_interface(i)};
        "menu.sync_project", "mod+alt+y", "mod+shift+y", idle, store::trigger_sync;
        "menu.build_target", "ctrl+f9", "mod+shift+b", idle, store::trigger_build;
        "analysis.build", "", "", always, store::analysis::show;
        "analysis.package", "", "", always, store::analysis::choose_package;
        "run_config.clean", "", "", idle, store::clean;
        "run_config.rebuild", "", "", idle, store::rebuild;
        "panels.build_cancel", "", "", store::can_cancel, store::cancel_active_build;
    }
    "menu.run" {
        "toolbar.run", "shift+f10", "ctrl+f5", || idle() && !store::run_output::stopping() && store::arkui_x::allows_run(), store::trigger_run;
        "toolbar.debug", "shift+f9", "f5", store::can_debug_active, store::trigger_debug;
        "run_tabs.rerun", "", "ctrl+shift+f5", store::debug_sessions::can_rerun, store::debug_sessions::rerun;
        "run_tabs.mute", "", "", store::can_mute_breakpoints, store::mute_breakpoints;
        "run_tabs.force_step", "alt+shift+f7", "", store::can_force_step_into, store::force_step_into;
        "run_config.edit", "", "", always, store::configurations::open;
        "panels.debug_stop", "ctrl+f2", "shift+f5", store::can_stop_debugging, store::stop_debugging;
        "panels.debug_step_over", "f8", "f10", store::can_resume, store::debug_step_over;
        "panels.debug_step_into", "f7", "f11", store::can_resume, store::debug_step_into;
        "panels.debug_step_out", "shift+f8", "shift+f11", store::can_resume, store::debug_step_out;
        "debugger.smart", "shift+f7", "shift+f7", store::can_smart_step, store::smart_step;
        "debugger.dump", "", "", || idle() && !store::debug_active(), crate::windows::debug_targets::core;
        "debugger.multiple", "", "", always, crate::windows::debug_targets::devices;
        "debugger.launch", "", "", || idle() && !store::run_output::stopping() && !store::debug_active(), crate::windows::launch::open;
        "debugger.cursor", "alt+f9", "ctrl+f10", store::can_resume, store::run_to_cursor;
        "debugger.force_cursor", "mod+alt+f9", "", store::can_resume, store::force_to_cursor;
        "debugger.restart", "", "", store::can_restart, store::restart_current;
        "debugger.goto", "", "", store::can_jump, store::jump_to_cursor;
        "debugger.evaluate", "alt+f8", "alt+shift+e", store::can_resume, crate::windows::evaluate::open;
        "debugger.resume", "f9", "", store::can_resume, store::debug_continue;
        "panels.debug_pause", "", "f6", store::can_pause, store::debug_pause;
        "debugger.line", "mod+f8", "f9", document, crate::windows::breakpoints::toggle;
        "debugger.toggle", "", "", document, crate::windows::breakpoints::toggle_enabled;
        "debugger.view", "mod+shift+f8", "", always, crate::windows::breakpoints::open;
        "debugger.apply", "", "", store::can_reload, store::apply_changes;
        "attach.menu", "", "", || idle() && !store::debug_active(), crate::windows::attach::open;
        "testing.run_all", "", "", store::testing::can_run, store::testing::run_all;
        "testing.rerun", "", "", store::testing::can_rerun, store::testing::rerun_failed;
        "testing.local_coverage", "", "", store::testing::can_cover, store::testing::run_coverage;
        "toolbar.run_anything", "", "", always, crate::modals::run_anything::open;
    }
    "menu.tools" {
        "coverage.import", "", "", can_import_coverage, store::import_report;
        "quality.title", "", "", always, crate::panels::quality::open;
        "quality.graphics", "", "", always, crate::panels::quality::graphics;
        "menu.open_device_manager", "", "", always, crate::windows::device::open_local_manager;
        "wireless.title", "", "", always, crate::windows::wireless::open;
        "menu.refresh_devices", "", "", always, store::refresh_devices;
        "menu.open_ohpm", "", "", always, store::open_ohpm_window;
    }
    "menu.settings" {
        "settings.appearance", "", "", always, store::open_preferences;
        "workbench.keymap", "", "", always, || store::select_settings_page(SettingsPage::Keymap);
        "plugins.title", "", "", always, store::open_plugin_settings;
        "welcome.toolchain_title", "", "", always, store::open_toolchain_settings;
        "settings.sdk_manager", "", "", always, store::open_sdk_settings;
        "settings.logging", "", "", always, || store::select_settings_page(SettingsPage::Logging);
    }
    "menu.help" {
        "tips.title", "", "", always, crate::tips::show;
        "maintenance.about", "", "", always, crate::maintenance::show_about;
        "learn.start", "", "", always, crate::workspace::quick_start::open;
        "learn.user_guide", "", "", always, crate::workspace::quick_start::open_guide;
        "maintenance.check", "", "", crate::maintenance::update_check_supported, crate::maintenance::manual_check;
        "maintenance.updates", "", "", always, || store::select_settings_page(SettingsPage::Updates);
        "maintenance.logs", "", "", always, crate::maintenance::logs;
        "maintenance.export", "", "", crate::maintenance::export_diagnostics_supported, crate::maintenance::export;
        "maintenance.snapshot", "", "", always, crate::maintenance::show_snapshot;
        "maintenance.issue", "", "", always, crate::maintenance::report;
        "maintenance.survey", "", "", crate::maintenance::survey_available, crate::maintenance::open_survey;
        "maintenance.plugins", "", "", always, crate::plugins::show_diagnosis;
        "maintenance.memory_settings", "", "", always, crate::maintenance::open_system;
    }
    "welcome.language_title" {
        "workbench.zh_cn", "", "", always, || store::set_ui_language(LanguageOption::ZhCn);
        "workbench.zh_tw", "", "", always, || store::set_ui_language(LanguageOption::ZhTw);
        "workbench.en", "", "", always, || store::set_ui_language(LanguageOption::En);
        "workbench.ru", "", "", always, || store::set_ui_language(LanguageOption::Ru);
    }
}

/// Shortcuts that intentionally share a key with a global command and dispatch
/// by editor context (Parameter Info vs Search Everywhere, Type Info vs palette).
pub(crate) fn contextual_shortcut(id: &str) -> bool {
    matches!(
        id,
        "source.parameter_info"
            | "source.type_info"
            | "window.hide_active_tool"
            | "inspection.hide"
            | "editor.stretch_left"
            | "editor.stretch_right"
            | "editor.stretch_top"
            | "editor.stretch_bottom"
    )
}

impl Action {
    fn eclipse_key(&self) -> Option<&'static str> {
        Some(match self.id {
            "workbench.definition" => "f3",
            "menu.references" => "ctrl+shift+g",
            "menu.find_in_files" => "ctrl+h",
            "editing.duplicate" => "ctrl+alt+down",
            "editing.delete" => "ctrl+d",
            "editing.add_caret_above" => "ctrl+alt+shift+up",
            "editing.add_caret_below" => "ctrl+alt+shift+down",
            "menu.code_format" => "ctrl+shift+f",
            "toolbar.debug" => "f11",
            "workbench.commands" => "ctrl+3",
            "tabs.search" => "",
            "navigation.mark" => "ctrl+f11",
            "source.types" => "ctrl+shift+h",
            _ => return None,
        })
    }

    fn visual_studio_key(&self) -> Option<&'static str> {
        Some(match self.id {
            "editing.delete" => "ctrl+shift+l",
            "menu.code_format" => "ctrl+shift+i",
            "workbench.definition" => "f12",
            _ => return None,
        })
    }

    fn resize_key(&self, apple: bool) -> Option<&'static str> {
        Some(match self.id {
            "window.resize_left" | "editor.stretch_left" => {
                if apple {
                    "ctrl+alt+left"
                } else {
                    "ctrl+alt+shift+left"
                }
            }
            "window.resize_right" | "editor.stretch_right" => {
                if apple {
                    "ctrl+alt+right"
                } else {
                    "ctrl+alt+shift+right"
                }
            }
            "window.resize_up" | "editor.stretch_top" => {
                if apple {
                    "ctrl+alt+up"
                } else {
                    "ctrl+alt+shift+up"
                }
            }
            "window.resize_down" | "editor.stretch_bottom" => {
                if apple {
                    "ctrl+alt+down"
                } else {
                    "ctrl+alt+shift+down"
                }
            }
            _ => return None,
        })
    }

    fn default_key(&self, preset: KeymapPreset, apple: bool) -> &'static str {
        if let Some(key) = self.resize_key(apple) {
            return if preset == KeymapPreset::Eclipse {
                ""
            } else {
                key
            };
        }
        // Type Info is a DevEco shortcut; other presets keep their own
        // Ctrl+Shift+P / Cmd+Shift+P command palette binding.
        if self.id == "source.type_info" && preset != KeymapPreset::DevEco {
            return "";
        }
        // DevEco opens Go to File with Cmd+Shift+O on macOS. Other presets
        // keep their own file picker bindings.
        if self.id == "workbench.goto_file" {
            return match (preset, apple) {
                (KeymapPreset::DevEco, true) => "mod+shift+o",
                _ => "",
            };
        }
        // DevEco uses F10 on macOS. The VS Code and Visual Studio presets
        // reserve F10 for Step Over, and Option+O produces a printable character.
        if apple && self.id == "cpp.switch" {
            return match preset {
                KeymapPreset::DevEco | KeymapPreset::Eclipse => "f10",
                KeymapPreset::VsCode | KeymapPreset::VisualStudio => "ctrl+alt+shift+o",
            };
        }
        if matches!(preset, KeymapPreset::VsCode | KeymapPreset::VisualStudio) {
            // F11 belongs to fullscreen on desktop hosts outside macOS.
            if !apple && self.id == "panels.debug_step_into" {
                return "alt+f11";
            }
            if apple {
                match self.id {
                    "editing.join" => return "ctrl+j",
                    "editing.expand" => return "ctrl+shift+cmd+right",
                    "editing.shrink" => return "ctrl+shift+cmd+left",
                    _ => {}
                }
            }
            if preset == KeymapPreset::VisualStudio
                && let Some(key) = self.visual_studio_key()
            {
                return key;
            }
            return self.vscode;
        }
        if preset == KeymapPreset::Eclipse
            && let Some(key) = self.eclipse_key()
        {
            return key;
        }
        if apple {
            match self.id {
                "navigation.back" => "mod+[",
                "navigation.forward" => "mod+]",
                "navigation.bar" => "cmd+up",
                "navigation.goto" => "mod+l",
                "navigation.mark" => "f3",
                "navigation.next_match" => "ctrl+g",
                "editing.select_all_occurrences" if preset == KeymapPreset::DevEco => "ctrl+cmd+g",
                "editing.select_previous_occurrence" if preset == KeymapPreset::DevEco => {
                    "ctrl+shift+g"
                }
                "editing.expand" => "alt+up",
                "editing.shrink" => "alt+down",
                "editing.delete" => "mod+backspace",
                // Option+A inserts a layout-specific character such as å
                // before GPUI receives a shortcut. Preserve Option text input.
                "source.show_api" => "ctrl+alt+a",
                "source.types" => "ctrl+h",
                "refactor_tools.delete" => "cmd+delete",
                "refactor_tools.surround" => "mod+alt+t",
                "toolbar.run" => "ctrl+r",
                "toolbar.debug" => "ctrl+d",
                "run_config.edit" => "ctrl+alt+d",
                "tabs.project" => "mod+1",
                "editor.close_tab" => "mod+w",
                "menu.code_format" => "mod+alt+l",
                "menu.reformat_file" => "mod+alt+shift+l",
                "editing.complete_statement" => "mod+shift+enter",
                "menu.build_target" => "mod+f9",
                "menu.settings" => "mod+,",
                "modals.workspace_symbol_title" => "mod+alt+o",
                "tabs.structure" => "mod+7",
                "tabs.debug" => "mod+5",
                "tabs.run" => "mod+4",
                "tabs.hilog" => "mod+alt+5",
                _ => self.deveco,
            }
        } else if self.id == "refactor_tools.override" {
            // On other desktops Open Project owns Ctrl+O globally. The
            // focused ArkTS editor handles the contextual command.
            ""
        } else {
            self.deveco
        }
    }

    fn keys<'a>(&self, prefs: &'a KeymapSettings, apple: bool) -> Vec<&'a str> {
        let overrides = prefs.overrides.get(&prefs.preset);
        if let Some(override_key) = overrides.and_then(|map| map.get(self.id)) {
            return if override_key.is_empty() {
                Vec::new()
            } else {
                vec![override_key]
            };
        }
        let key = self.default_key(prefs.preset, apple);
        // Older DevEco profiles could explicitly bind Shift+F12 to Find
        // References. The new Restore default must not shadow a user binding.
        if self.id == "layouts.restore"
            && prefs.preset == KeymapPreset::DevEco
            && let Some(overrides) = overrides
            && let Ok(stroke) = Keystroke::parse_with(key, apple)
            && overrides.iter().any(|(id, value)| {
                Keystroke::parse_with(value, apple) == Ok(stroke)
                    && ACTIONS.iter().any(|a| a.id == id)
            })
        {
            return Vec::new();
        }
        let mut keys = Vec::new();
        if !key.is_empty() {
            // A user binding already on this stroke keeps ownership when the
            // DevEco profile gains a new default.
            let claimed = if self.id == "workbench.goto_file"
                && prefs.preset == KeymapPreset::DevEco
                && let Some(overrides) = overrides
                && let Ok(stroke) = Keystroke::parse_with(key, apple)
            {
                overrides.iter().any(|(id, value)| {
                    ACTIONS.iter().any(|a| a.id == id)
                        && Keystroke::parse_with(value, apple) == Ok(stroke)
                })
            } else {
                false
            };
            if !claimed {
                keys.push(key);
            }
        }
        // Preserve the original workbench accelerators until explicitly overridden.
        if prefs.preset == KeymapPreset::DevEco {
            match self.id {
                "source.quick_def" if apple => keys.push("mod+y"),
                "source.quick_doc" => keys.push("ctrl+q"),
                "source.parameter_info" if apple => keys.push("ctrl+p"),
                "editor.close_tab" if apple => keys.push("ctrl+f4"),
                "menu.code_format" if apple => keys.push("ctrl+alt+l"),
                "tabs.project" if !apple => keys.push("mod+1"),
                "modals.workspace_symbol_title" => keys.push("ctrl+shift+o"),
                "menu.settings" if !apple => keys.push("mod+,"),
                "workbench.commands" => keys.push("mod+shift+a"),
                "lookup.find" if apple => keys.push("ctrl+f"),
                "navigation.goto" if apple => keys.push("mod+g"),
                "lookup.replace" if apple => keys.push("mod+h"),
                "lookup.replace" => keys.push("ctrl+h"),
                "source.show_api" if apple => keys.push("alt+a"),
                "lookup.files" => keys.push("ctrl+shift+h"),
                "window.select_next_tab" if apple => keys.push("ctrl+right"),
                "window.select_previous_tab" if apple => keys.push("ctrl+left"),
                _ => {}
            }
        }
        keys
    }
}

#[derive(Clone)]
struct Preferences(KeymapSettings);
impl Default for Preferences {
    fn default() -> Self {
        Self(app_services().project.load_keymap().unwrap_or_else(|err| {
            log::error!("Failed to load keymap: {err}");
            KeymapSettings::default()
        }))
    }
}

pub(crate) fn apply_keymap(value: KeymapSettings) {
    global::<Preferences>().set(Preferences(value));
}
pub(crate) fn settings() -> KeymapSettings {
    global::<Preferences>().get().0
}

pub(crate) fn runtime_os() -> nsh_core::platform::Os {
    nsh_core::element::try_os().unwrap_or(if cfg!(target_os = "macos") {
        nsh_core::platform::Os::MacOs
    } else if cfg!(target_os = "windows") {
        nsh_core::platform::Os::Windows
    } else {
        nsh_core::platform::Os::Linux
    })
}

pub(crate) fn runtime_apple_keys() -> bool {
    nsh_core::element::try_apple_keys().unwrap_or(cfg!(target_os = "macos"))
}

pub(crate) fn action_label(id: &str) -> String {
    if id == "window.hide_all_tools" && store::dock::can_restore_all_tools() {
        return nsh_core::t!("window.restore_all_tools");
    }
    if id == "window.maximize_tool" && store::dock::is_active_tool_maximized() {
        return nsh_core::t!("window.restore_tool");
    }
    if id == "editor.maximize" && store::editor_group_maximized() {
        return nsh_core::t!("editor.normalize_splits");
    }
    nsh_core::t!(id)
}

pub(crate) fn shortcut(id: &str) -> Option<String> {
    let prefs = settings();
    // Menus and stripes have shorter labels than their registered actions.
    let action = match id {
        "toolbar.build" => "menu.build_target",
        "toolbar.sync" => "menu.sync_project",
        "vcs.git" => "vcs.open",
        "menu.toggle_explorer" => "workbench.left",
        "menu.sdk_manager" => "settings.sdk_manager",
        "menu.sdk_settings" => "welcome.toolchain_title",
        "tabs.device" => "menu.open_device_manager",
        "tabs.ohpm" => "menu.open_ohpm",
        _ => id,
    };
    if action == "refactor_tools.override" && shares_open(&prefs, runtime_apple_keys()) {
        return Some("ctrl+o".into());
    }
    shortcut_for(action, &prefs).or_else(|| match action {
        "menu.open_ohpm" => shortcut_for("kit.ohpm", &prefs),
        "kit.ohpm" => shortcut_for("menu.open_ohpm", &prefs),
        _ => None,
    })
}

pub(crate) fn shortcut_display(id: &str) -> Option<String> {
    let keys = shortcut(id)?;
    let formatted = match keys.trim() {
        "mouse:middle" | "mouse:wheel" => crate::i18n::tr_string("workbench.mouse_middle")(),
        "mouse:back" | "mouse:button3" => crate::i18n::tr_string("workbench.mouse_back")(),
        "mouse:forward" | "mouse:button4" => crate::i18n::tr_string("workbench.mouse_forward")(),
        s if s.starts_with("mouse:button") => crate::i18n::tr_string("workbench.mouse_button")(),
        other => other
            .split_whitespace()
            .map(key_label)
            .collect::<Vec<_>>()
            .join(" "),
    };
    Some(formatted)
}

fn shortcut_for(id: &str, prefs: &KeymapSettings) -> Option<String> {
    // Help shows the DevEco alternate for the same command as Navigate.
    // A user override replaces both shortcuts, including an empty binding.
    let alternate = id == "menu.find_action";
    let command = if alternate { "workbench.commands" } else { id };
    let apple = runtime_apple_keys();
    let keys = ACTIONS.iter().find(|a| a.id == command)?.keys(prefs, apple);
    let key = if alternate { keys.last() } else { keys.first() };
    key.filter(|k| keymap::usable_binding(k, runtime_os(), apple))
        .map(|k| k.to_string())
}

pub(crate) const PLUGIN_OVERRIDE_PREFIX: &str = "plugin:";

pub(crate) fn plugin_override_id(command_id: &str) -> String {
    format!("{PLUGIN_OVERRIDE_PREFIX}{command_id}")
}

/// Resolve a plugin command's effective keybinding from keymap overrides.
/// An empty override explicitly unbinds a command that ships with a shortcut.
pub(crate) fn plugin_key(
    command_id: &str,
    default_key: &str,
    prefs: &KeymapSettings,
) -> Option<String> {
    if let Some(value) = prefs
        .overrides
        .get(&prefs.preset)
        .and_then(|map| map.get(&plugin_override_id(command_id)))
    {
        let value = value.trim();
        return (!value.is_empty()).then(|| value.to_owned());
    }
    let value = default_key.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

pub(crate) fn contextual_override() -> bool {
    let prefs = settings();
    shares_open(&prefs, apple_keys())
}

fn shares_open(prefs: &KeymapSettings, apple: bool) -> bool {
    !apple
        && prefs.preset == KeymapPreset::DevEco
        && prefs.overrides.get(&prefs.preset).is_none_or(|map| {
            !map.contains_key("refactor_tools.override") && !map.contains_key("menu.open_project")
        })
}

pub(crate) fn bindings() -> Vec<(&'static Action, String, Keystroke)> {
    bindings_for(&settings())
}

pub(crate) fn bindings_for(prefs: &KeymapSettings) -> Vec<(&'static Action, String, Keystroke)> {
    bindings_for_os(prefs, runtime_os(), runtime_apple_keys())
}

pub(crate) fn bindings_for_os(
    prefs: &KeymapSettings,
    os: nsh_core::platform::Os,
    apple: bool,
) -> Vec<(&'static Action, String, Keystroke)> {
    let mut out = Vec::new();
    for action in ACTIONS {
        for key in action.keys(prefs, apple) {
            if let Ok(stroke) = Keystroke::parse_with(key, apple)
                && stroke.reserved(os).is_none()
            {
                out.push((action, key.to_owned(), stroke));
            }
        }
    }
    out
}

pub(crate) fn action_chords_for_os(
    prefs: &KeymapSettings,
    os: nsh_core::platform::Os,
    apple: bool,
) -> Vec<(Keystroke, Keystroke)> {
    let mut out = Vec::new();
    for action in ACTIONS {
        for key in action.keys(prefs, apple) {
            let tokens: Vec<&str> = key.split_whitespace().collect();
            if tokens.len() == 2
                && let (Ok(first), Ok(second)) = (
                    Keystroke::parse_with(tokens[0], apple),
                    Keystroke::parse_with(tokens[1], apple),
                )
                && first.reserved(os).is_none()
                && second.reserved(os).is_none()
            {
                out.push((first, second));
            }
        }
    }
    out
}

// NSH also binds several editor keys internally. Reassigning or removing
// one must not cause its original command to reappear under the shortcut.
pub(crate) fn released_editor_keys(bindings: &[(&Action, String, Keystroke)]) -> Vec<&'static str> {
    let prefs = settings();
    let apple = runtime_apple_keys();
    let Some(overrides) = prefs.overrides.get(&prefs.preset) else {
        return Vec::new();
    };
    let plugin_strokes = plugins::effective_single_strokes(&prefs);
    ACTIONS
        .iter()
        .filter(|a| {
            overrides.contains_key(a.id)
                && (a.id.starts_with("editing.")
                    || matches!(a.id, "navigation.next_match" | "source.super"))
        })
        .map(|a| a.default_key(prefs.preset, apple))
        .filter(|key| {
            Keystroke::parse_with(key, apple).is_ok_and(|stroke| {
                !bindings.iter().any(|(_, _, other)| *other == stroke)
                    && !plugin_strokes.contains(&stroke)
            })
        })
        .collect()
}

// Bind these only in the focused source editor. In particular, macOS text
// inputs own Ctrl+T, Ctrl+H and printable Option combinations. The native
// application menu must use the same policy, including user overrides.
pub(crate) fn editor_only(id: &str) -> bool {
    let apple = runtime_apple_keys();
    id.starts_with("editing.")
        || id.starts_with("refactor_tools.")
        || matches!(id, "navigation.next_match" | "modals.code_actions_title")
        || (apple && matches!(id, "source.show_api" | "source.this" | "source.types"))
}

fn panel_resize_for_editor_stretch(id: &str) -> Option<&'static str> {
    match id {
        "editor.stretch_left" => Some("window.resize_left"),
        "editor.stretch_right" => Some("window.resize_right"),
        "editor.stretch_top" => Some("window.resize_up"),
        "editor.stretch_bottom" => Some("window.resize_down"),
        _ => None,
    }
}

fn editor_stretch_for_panel_resize(id: &str) -> Option<&'static str> {
    match id {
        "window.resize_left" => Some("editor.stretch_left"),
        "window.resize_right" => Some("editor.stretch_right"),
        "window.resize_up" => Some("editor.stretch_top"),
        "window.resize_down" => Some("editor.stretch_bottom"),
        _ => None,
    }
}

pub(crate) fn bind(welcome: bool) {
    // Each effect owns its bindings. A preset change disposes the old ones first.
    effect(move || {
        let apple = runtime_apple_keys();
        let active: Vec<_> = bindings()
            .into_iter()
            .filter(|(action, _, _)| {
                !editor_only(action.id)
                    && (!welcome
                        || matches!(
                            action.id,
                            "menu.settings"
                                | "menu.open_project"
                                | "learn.start"
                                | "learn.user_guide"
                                | "appearance.zoom_in"
                                | "appearance.zoom_out"
                                | "appearance.zoom_reset"
                                | "appearance.ui_font"
                        ))
            })
            .collect();
        let hide_active_stroke = active
            .iter()
            .find(|(a, _, _)| a.id == "window.hide_active_tool")
            .map(|(_, _, stroke)| *stroke);
        let inspection_stroke = active
            .iter()
            .find(|(a, _, _)| a.id == "inspection.hide")
            .map(|(_, _, stroke)| *stroke);
        let shared_hide_stroke =
            hide_active_stroke.is_some() && hide_active_stroke == inspection_stroke;
        for (action, key, _) in &active {
            if shared_hide_stroke && action.id == "inspection.hide" {
                continue;
            }
            if let Some(editor_id) = editor_stretch_for_panel_resize(action.id)
                && active
                    .iter()
                    .any(|(other, other_key, _)| other.id == editor_id && other_key == key)
            {
                // The editor stretch binding dispatches between the focused
                // editor and an active tool window for the shared shortcut.
                continue;
            }
            let action = *action;
            if let Some(panel_id) = panel_resize_for_editor_stretch(action.id) {
                let panel_shared = active
                    .iter()
                    .any(|(other, other_key, _)| other.id == panel_id && other_key == key);
                crate::bind_main_shortcut(key, move || {
                    if store::dock::active_tool().is_some() {
                        if panel_shared {
                            let panel = crate::workbench::action(panel_id);
                            if (panel.enabled)() {
                                (panel.run)();
                            }
                        }
                    } else if (action.enabled)() {
                        (action.run)();
                    }
                });
            } else if action.id == "window.hide_active_tool" {
                crate::bind_main_shortcut(key, move || {
                    hide_active_tool_shortcut(shared_hide_stroke);
                });
            } else if action.id == "window.hide_all_tools" {
                crate::bind_main_shortcut(key, || run_dock_shortcut("window.hide_all_tools"));
            } else if action.id == "window.jump_to_last_tool" {
                crate::bind_main_shortcut(key, || run_dock_shortcut("window.jump_to_last_tool"));
            } else if action.id == "window.maximize_tool" {
                crate::bind_main_shortcut(key, || run_dock_shortcut("window.maximize_tool"));
            } else if action.id.starts_with("window.move_to_") {
                let id = action.id;
                crate::bind_main_shortcut(key, move || run_dock_shortcut(id));
            } else {
                crate::bind_main_shortcut(key, move || {
                    if (action.enabled)() {
                        (action.run)()
                    }
                });
            }
        }
        if !welcome {
            for digit in BOOKMARK_MNEMONICS.chars().filter(char::is_ascii_digit) {
                let key = format!("ctrl+{digit}");
                // On non-Apple platforms `mod+digit` resolves to `ctrl+digit`; dispatch
                // the shadowed workbench command unless a mnemonic bookmark actually uses it.
                let fallback = Keystroke::parse_with(&key, apple).ok().and_then(|target| {
                    active
                        .iter()
                        .rev()
                        .find(|(_, _, stroke)| *stroke == target)
                        .map(|(action, _, _)| *action)
                });
                crate::bind_main_shortcut(&key, move || {
                    if !store::navigation::jump_to_mnemonic(digit)
                        && let Some(action) = fallback
                        && (action.enabled)()
                    {
                        (action.run)();
                    }
                });
            }
        }
    });
}

use nsh_core::keymap::Modifiers;
use std::time::{Duration, Instant};

#[derive(Default, Copy, Clone, PartialEq)]
pub(crate) struct DoubleShift {
    down: bool,
    first: Option<Instant>,
}

impl DoubleShift {
    fn transition(&mut self, m: Modifiers, chord: bool, now: Instant) -> bool {
        let pressed = m.shift && !self.down;
        self.down = m.shift;
        if chord || m.ctrl || m.cmd || m.alt {
            self.first = None;
        } else if pressed {
            if self
                .first
                .take()
                .is_some_and(|first| now.duration_since(first) <= Duration::from_millis(400))
            {
                return true;
            }
            self.first = Some(now);
        }
        false
    }
}

pub(crate) fn cancel_shift_tap() {
    let state = crate::projects::local::<DoubleShift>();
    if state.get_untracked().first.is_some() {
        state.update(|s| s.first = None);
    }
}

pub(crate) fn shift_held() -> bool {
    crate::projects::local::<DoubleShift>().get_untracked().down
}

pub(crate) fn key(state: Signal<DoubleShift>, e: &nsh_core::KeyEvent) {
    if !e.modifiers.ctrl && !e.modifiers.cmd {
        store::navigation::end_cycle();
    }
    modifiers(
        state,
        e.modifiers,
        e.key.as_ref() != "Shift" || e.cancelled || e.is_composing,
    );
}

// Some desktop hosts deliver modifier-only transitions via pointer events
// even when the pointer has not moved. Deduplicate them with hardware keys.
pub(crate) fn modifiers(state: Signal<DoubleShift>, m: Modifiers, chord: bool) {
    let mut tap = state.get_untracked();
    if tap.down == m.shift && tap.first.is_none() {
        return;
    }
    let open = tap.transition(m, chord || crate::modals::is_open(), Instant::now());
    state.set(tap);
    if open {
        plugins::open_everywhere()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[component]
    fn SplitInspection() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        bind(false);
        store::dock::Tool::Bottom(BottomTab::Problems).move_to(store::dock::Slot::LeftBottom);
        store::select_bottom_stripe_tab(BottomTab::Debug);
        text(|| {
            format!(
                "Problems {} Debug {}",
                BottomTab::Problems.visible(),
                BottomTab::Debug.visible()
            )
        })
    }

    #[test]
    fn hide_problems_does_not_close_another_docked_panel() -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SplitInspection>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Problems true Debug true")?;
        app.press_key("shift+escape")?;
        app.wait_for("Problems false Debug true")
    }

    #[test]
    fn header_source_preserves_debug_shortcuts_on_macos() {
        let switch = ACTIONS.iter().find(|a| a.id == "cpp.switch").unwrap();
        for (preset, shortcut) in [
            (KeymapPreset::DevEco, "f10"),
            (KeymapPreset::VsCode, "ctrl+alt+shift+o"),
        ] {
            let mut prefs = KeymapSettings {
                preset,
                ..Default::default()
            };
            assert_eq!(switch.keys(&prefs, false), ["alt+o"]);
            assert_eq!(switch.keys(&prefs, true), [shortcut]);
            prefs
                .overrides
                .entry(preset)
                .or_default()
                .insert(switch.id.into(), "ctrl+f8".into());
            assert_eq!(switch.keys(&prefs, true), ["ctrl+f8"]);
        }
    }

    #[test]
    fn override_does_not_take_over_open_or_an_explicit_remapping() {
        let mut prefs = KeymapSettings::default();
        assert_eq!(action("menu.open_project").keys(&prefs, false), ["mod+o"]);
        assert_eq!(action("menu.open_project").keys(&prefs, true), ["mod+o"]);
        assert_eq!(
            action("refactor_tools.override").keys(&prefs, true),
            ["ctrl+o"]
        );
        assert!(shares_open(&prefs, false));
        assert!(!shares_open(&prefs, true));
        prefs
            .overrides
            .entry(prefs.preset)
            .or_default()
            .insert("refactor_tools.override".into(), String::new());
        assert!(!shares_open(&prefs, false));
    }

    #[test]
    fn named_layouts_restore_shortcut_respects_the_preset_and_user_binding() {
        let mut prefs = KeymapSettings::default();
        let restore = action("layouts.restore");
        let references = action("menu.references");
        for apple in [true, false] {
            assert_eq!(restore.keys(&prefs, apple), ["shift+f12"]);
            assert_eq!(references.keys(&prefs, apple), ["alt+f7"]);
        }
        let overrides = prefs.overrides.entry(KeymapPreset::DevEco).or_default();
        overrides.insert(references.id.into(), "Shift+F12".into());
        for apple in [true, false] {
            assert_eq!(references.keys(&prefs, apple), ["Shift+F12"]);
            assert!(restore.keys(&prefs, apple).is_empty());
        }
        prefs
            .overrides
            .entry(KeymapPreset::DevEco)
            .or_default()
            .insert(restore.id.into(), "ctrl+alt+9".into());
        assert_eq!(restore.keys(&prefs, true), ["ctrl+alt+9"]);
        prefs.preset = KeymapPreset::VsCode;
        assert!(restore.keys(&prefs, true).is_empty());
        assert_eq!(references.keys(&prefs, true), ["shift+f12"]);
    }

    #[test]
    fn presets_have_no_duplicate_or_invalid_shortcuts() {
        for preset in [KeymapPreset::DevEco, KeymapPreset::VsCode] {
            for apple in [false, true] {
                let prefs = KeymapSettings {
                    preset,
                    ..Default::default()
                };
                let mut seen: Vec<(Keystroke, &'static str)> = Vec::new();
                for action in ACTIONS {
                    for key in action.keys(&prefs, apple) {
                        let stroke = Keystroke::parse_with(key, apple).unwrap();
                        if let Some((_, other)) = seen.iter().find(|(s, _)| *s == stroke) {
                            let disjoint_editor = editor_only(action.id) != editor_only(other);
                            assert!(
                                contextual_shortcut(action.id)
                                    || contextual_shortcut(other)
                                    || disjoint_editor,
                                "{preset:?} {key} {} duplicates {other}",
                                action.id
                            );
                        }
                        seen.push((stroke, action.id));
                    }
                }
            }
        }
    }

    #[test]
    fn tool_window_resize_shortcuts_follow_platform_and_preset() {
        fn action(id: &str) -> &'static Action {
            ACTIONS.iter().find(|a| a.id == id).unwrap()
        }
        for preset in [
            KeymapPreset::DevEco,
            KeymapPreset::VsCode,
            KeymapPreset::VisualStudio,
        ] {
            let prefs = KeymapSettings {
                preset,
                ..Default::default()
            };
            assert_eq!(
                action("window.resize_left").keys(&prefs, true),
                ["ctrl+alt+left"]
            );
            assert_eq!(
                action("window.resize_right").keys(&prefs, true),
                ["ctrl+alt+right"]
            );
            assert_eq!(
                action("window.resize_up").keys(&prefs, true),
                ["ctrl+alt+up"]
            );
            assert_eq!(
                action("window.resize_down").keys(&prefs, true),
                ["ctrl+alt+down"]
            );
            assert_eq!(
                action("window.resize_left").keys(&prefs, false),
                ["ctrl+alt+shift+left"]
            );
            assert_eq!(
                action("window.resize_right").keys(&prefs, false),
                ["ctrl+alt+shift+right"]
            );
            assert_eq!(
                action("window.resize_up").keys(&prefs, false),
                ["ctrl+alt+shift+up"]
            );
            assert_eq!(
                action("window.resize_down").keys(&prefs, false),
                ["ctrl+alt+shift+down"]
            );
        }
        let eclipse = KeymapSettings {
            preset: KeymapPreset::Eclipse,
            ..Default::default()
        };
        for apple in [false, true] {
            assert!(
                action("window.resize_left")
                    .keys(&eclipse, apple)
                    .is_empty()
            );
        }
    }

    #[test]
    fn editor_stretch_shortcuts_mirror_tool_window_resize_and_rebind() {
        fn action(id: &str) -> &'static Action {
            ACTIONS.iter().find(|a| a.id == id).unwrap()
        }
        assert!(contextual_shortcut("editor.stretch_left"));
        assert!(contextual_shortcut("editor.stretch_right"));
        assert!(contextual_shortcut("editor.stretch_top"));
        assert!(contextual_shortcut("editor.stretch_bottom"));
        for preset in [
            KeymapPreset::DevEco,
            KeymapPreset::VsCode,
            KeymapPreset::VisualStudio,
        ] {
            let prefs = KeymapSettings {
                preset,
                ..Default::default()
            };
            for apple in [false, true] {
                for (stretch, resize) in [
                    ("editor.stretch_left", "window.resize_left"),
                    ("editor.stretch_right", "window.resize_right"),
                    ("editor.stretch_top", "window.resize_up"),
                    ("editor.stretch_bottom", "window.resize_down"),
                ] {
                    assert_eq!(
                        action(stretch).keys(&prefs, apple),
                        action(resize).keys(&prefs, apple),
                        "{stretch} vs {resize}"
                    );
                }
            }
        }
        let eclipse = KeymapSettings {
            preset: KeymapPreset::Eclipse,
            ..Default::default()
        };
        for apple in [false, true] {
            for direction in ["left", "right", "top", "bottom"] {
                assert!(
                    action(&format!("editor.stretch_{direction}"))
                        .keys(&eclipse, apple)
                        .is_empty()
                );
            }
        }
        let mut prefs = KeymapSettings::default();
        prefs
            .overrides
            .entry(KeymapPreset::DevEco)
            .or_default()
            .insert("editor.stretch_left".into(), "ctrl+alt+9".into());
        assert_eq!(
            action("editor.stretch_left").keys(&prefs, true),
            ["ctrl+alt+9"]
        );
        assert_eq!(
            action("window.resize_left").keys(&prefs, true),
            ["ctrl+alt+left"]
        );
    }

    #[test]
    fn editor_defaults_and_custom_bindings_are_preset_specific() {
        let mut prefs = KeymapSettings::default();
        assert_eq!(action("run_config.edit").keys(&prefs, true), ["ctrl+alt+d"]);
        assert_eq!(action("toolbar.debug").keys(&prefs, true), ["ctrl+d"]);
        assert_eq!(
            action("run_tabs.force_step").keys(&prefs, true),
            ["alt+shift+f7"]
        );
        assert_eq!(action("editing.expand").keys(&prefs, false), ["ctrl+w"]);
        assert_eq!(action("editing.expand").keys(&prefs, true), ["alt+up"]);
        for apple in [false, true] {
            assert_eq!(action("editing.duplicate").keys(&prefs, apple), ["mod+d"]);
            assert_eq!(action("navigation.next_error").keys(&prefs, apple), ["f2"]);
            assert_eq!(
                action("navigation.previous_error").keys(&prefs, apple),
                ["shift+f2"]
            );
            assert_eq!(
                action("modals.rename_symbol_title").keys(&prefs, apple),
                ["shift+f6"]
            );
            assert_eq!(
                action("editing.move_up").keys(&prefs, apple),
                ["shift+alt+up"]
            );
        }
        prefs
            .overrides
            .entry(KeymapPreset::DevEco)
            .or_default()
            .insert("editing.duplicate".into(), "ctrl+alt+d".into());
        prefs.preset = KeymapPreset::VsCode;
        assert_eq!(
            action("editing.duplicate").keys(&prefs, false),
            ["shift+alt+down"]
        );
        assert_eq!(
            action("navigation.next_match").keys(&prefs, false),
            ["mod+d"]
        );
        assert_eq!(
            action("modals.rename_symbol_title").keys(&prefs, false),
            ["f2"]
        );
        assert_eq!(action("navigation.next_error").keys(&prefs, false), ["f8"]);
        prefs.preset = KeymapPreset::DevEco;
        assert_eq!(
            action("editing.duplicate").keys(&prefs, false),
            ["ctrl+alt+d"]
        );
    }

    #[test]
    fn hierarchy_and_replace_follow_platform_and_preset() {
        let action = |id| ACTIONS.iter().find(|a| a.id == id).unwrap();
        let replace = action("lookup.replace");
        let types = action("source.types");
        let mut prefs = KeymapSettings {
            preset: KeymapPreset::DevEco,
            ..Default::default()
        };
        assert_eq!(types.keys(&prefs, true), ["ctrl+h"]);
        assert_eq!(replace.keys(&prefs, true), ["mod+r", "mod+h"]);
        assert_eq!(types.keys(&prefs, false), ["ctrl+alt+t"]);
        assert_eq!(replace.keys(&prefs, false), ["mod+r", "ctrl+h"]);
        prefs.preset = KeymapPreset::VsCode;
        for apple in [false, true] {
            assert_eq!(replace.keys(&prefs, apple), ["ctrl+h"]);
            assert!(types.keys(&prefs, apple).is_empty());
        }
    }

    #[test]
    fn double_shift_ignores_repeats_chords_and_slow_presses() {
        let start = Instant::now();
        let mut state = DoubleShift::default();
        let mut event = |ms, shift, chord| {
            state.transition(
                Modifiers {
                    shift,
                    ..Default::default()
                },
                chord,
                start + Duration::from_millis(ms),
            )
        };
        assert!(!event(0, true, false));
        assert!(!event(10, true, false));
        assert!(!event(20, false, false));
        assert!(!event(500, true, false));
        assert!(!event(510, true, true));
        assert!(!event(520, false, false));
        assert!(!event(530, true, false));
        assert!(!event(540, false, false));
        assert!(event(550, true, false));
    }

    #[test]
    fn find_tool_window_shortcut_matches_platform_and_respects_overrides() {
        let find = ACTIONS.iter().find(|a| a.id == "tabs.search").unwrap();
        let programming_agent = ACTIONS
            .iter()
            .find(|a| a.id == "programming_agent.title")
            .unwrap();
        let mut prefs = KeymapSettings::default();
        for apple in [false, true] {
            assert_eq!(find.keys(&prefs, apple), ["mod+3"]);
            assert_eq!(programming_agent.keys(&prefs, apple), ["alt+3"]);
        }

        prefs.preset = KeymapPreset::Eclipse;
        assert!(find.keys(&prefs, false).is_empty());
        assert_eq!(
            ACTIONS
                .iter()
                .find(|a| a.id == "workbench.commands")
                .unwrap()
                .keys(&prefs, false),
            ["ctrl+3"]
        );

        for preset in [KeymapPreset::VsCode, KeymapPreset::VisualStudio] {
            prefs.preset = preset;
            for apple in [false, true] {
                assert!(find.keys(&prefs, apple).is_empty());
            }
        }

        prefs.preset = KeymapPreset::DevEco;
        prefs
            .overrides
            .entry(KeymapPreset::DevEco)
            .or_default()
            .insert("tabs.search".into(), "ctrl+alt+3".into());
        for apple in [false, true] {
            assert_eq!(find.keys(&prefs, apple), ["ctrl+alt+3"]);
        }
        prefs
            .overrides
            .entry(KeymapPreset::DevEco)
            .or_default()
            .insert("tabs.search".into(), String::new());
        for apple in [false, true] {
            assert!(find.keys(&prefs, apple).is_empty());
        }
    }

    #[test]
    fn direct_search_shortcuts_follow_deveco_macos_and_preserve_presets_and_overrides() {
        let files = action("workbench.goto_file");
        let class = action("workbench.goto_class");
        let text = action("workbench.goto_text");
        let symbol = action("modals.workspace_symbol_title");
        let mut prefs = KeymapSettings::default();
        assert_eq!(files.keys(&prefs, true), ["mod+shift+o"]);
        assert_eq!(
            Keystroke::parse_with("mod+shift+o", true)
                .unwrap()
                .label(nsh_core::platform::Os::MacOs, true),
            "⇧⌘O"
        );
        assert!(files.keys(&prefs, false).is_empty());
        assert_eq!(symbol.keys(&prefs, true), ["mod+alt+o", "ctrl+shift+o"]);
        assert_eq!(
            symbol.keys(&prefs, false),
            ["ctrl+alt+shift+n", "ctrl+shift+o"]
        );
        for apple in [false, true] {
            assert!(class.keys(&prefs, apple).is_empty());
            assert!(text.keys(&prefs, apple).is_empty());
        }

        for preset in [
            KeymapPreset::VsCode,
            KeymapPreset::Eclipse,
            KeymapPreset::VisualStudio,
        ] {
            prefs = KeymapSettings {
                preset,
                ..Default::default()
            };
            for apple in [false, true] {
                assert!(files.keys(&prefs, apple).is_empty(), "{preset:?} {apple}");
                assert!(class.keys(&prefs, apple).is_empty(), "{preset:?} {apple}");
                assert!(text.keys(&prefs, apple).is_empty(), "{preset:?} {apple}");
            }
        }
        prefs.preset = KeymapPreset::VsCode;
        assert_eq!(symbol.keys(&prefs, true), ["mod+shift+o"]);

        prefs = KeymapSettings::default();
        prefs
            .overrides
            .entry(KeymapPreset::DevEco)
            .or_default()
            .insert(files.id.into(), "ctrl+alt+9".into());
        assert_eq!(files.keys(&prefs, true), ["ctrl+alt+9"]);

        prefs = KeymapSettings::default();
        prefs
            .overrides
            .entry(KeymapPreset::DevEco)
            .or_default()
            .insert(symbol.id.into(), "mod+shift+o".into());
        assert!(files.keys(&prefs, true).is_empty());
        assert_eq!(symbol.keys(&prefs, true), ["mod+shift+o"]);

        prefs = KeymapSettings::default();
        prefs
            .overrides
            .entry(KeymapPreset::DevEco)
            .or_default()
            .insert("menu.open_ohpm".into(), "mod+shift+o".into());
        assert!(files.keys(&prefs, true).is_empty());
        assert_eq!(action("menu.open_ohpm").keys(&prefs, true), ["mod+shift+o"]);

        prefs
            .overrides
            .entry(KeymapPreset::DevEco)
            .or_default()
            .insert(files.id.into(), String::new());
        assert!(files.keys(&prefs, true).is_empty());
    }

    #[test]
    fn maximize_tool_window_shortcut_matches_platform_and_respects_presets_and_overrides() {
        let maximize = ACTIONS
            .iter()
            .find(|a| a.id == "window.maximize_tool")
            .unwrap();
        let mut prefs = KeymapSettings::default();
        for (os, apple, expected_label) in [
            (nsh_core::platform::Os::MacOs, true, "⇧⌘'"),
            (nsh_core::platform::Os::Windows, false, "Ctrl+Shift+'"),
            (nsh_core::platform::Os::Linux, false, "Ctrl+Shift+'"),
        ] {
            assert_eq!(maximize.keys(&prefs, apple), ["mod+shift+'"]);
            let stroke = Keystroke::parse_with("mod+shift+'", apple).unwrap();
            assert!(stroke.reserved(os).is_none());
            assert_eq!(stroke.label(os, apple), expected_label);
            let menu_shortcut = nsh_core::desktop::Shortcut::parse("mod+shift+'", apple).unwrap();
            assert_eq!(menu_shortcut.label_for(os), expected_label);
        }

        prefs.preset = KeymapPreset::Eclipse;
        for apple in [false, true] {
            assert_eq!(maximize.keys(&prefs, apple), ["mod+shift+'"]);
        }

        for preset in [KeymapPreset::VsCode, KeymapPreset::VisualStudio] {
            prefs.preset = preset;
            for apple in [false, true] {
                assert!(maximize.keys(&prefs, apple).is_empty());
            }
        }

        prefs.preset = KeymapPreset::DevEco;
        prefs
            .overrides
            .entry(KeymapPreset::DevEco)
            .or_default()
            .insert("window.maximize_tool".into(), "ctrl+alt+m".into());
        for apple in [false, true] {
            assert_eq!(maximize.keys(&prefs, apple), ["ctrl+alt+m"]);
        }
        prefs
            .overrides
            .entry(KeymapPreset::DevEco)
            .or_default()
            .insert("window.maximize_tool".into(), String::new());
        for apple in [false, true] {
            assert!(maximize.keys(&prefs, apple).is_empty());
        }
    }

    #[test]
    fn splitter_navigation_shortcuts_are_configurable() {
        let previous = action("editor.previous_splitter");
        let next = action("editor.next_splitter");
        let mut prefs = KeymapSettings::default();
        for apple in [false, true] {
            assert_eq!(previous.keys(&prefs, apple), ["mod+alt+left"]);
            assert_eq!(next.keys(&prefs, apple), ["mod+alt+right"]);
        }
        prefs
            .overrides
            .entry(KeymapPreset::DevEco)
            .or_default()
            .insert("editor.previous_splitter".into(), "ctrl+alt+9".into());
        prefs
            .overrides
            .entry(KeymapPreset::DevEco)
            .or_default()
            .insert("editor.next_splitter".into(), "ctrl+alt+0".into());
        for apple in [false, true] {
            assert_eq!(previous.keys(&prefs, apple), ["ctrl+alt+9"]);
            assert_eq!(next.keys(&prefs, apple), ["ctrl+alt+0"]);
        }
        prefs
            .overrides
            .entry(KeymapPreset::DevEco)
            .or_default()
            .insert("editor.previous_splitter".into(), String::new());
        for apple in [false, true] {
            assert!(previous.keys(&prefs, apple).is_empty());
        }
    }

    #[test]
    fn file_structure_popup_shortcut_is_configurable() {
        let structure = action("menu.file_structure");
        let mut prefs = KeymapSettings::default();
        for apple in [false, true] {
            assert_eq!(structure.keys(&prefs, apple), ["mod+f12"]);
        }
        prefs
            .overrides
            .entry(KeymapPreset::DevEco)
            .or_default()
            .insert("menu.file_structure".into(), "ctrl+alt+f".into());
        for apple in [false, true] {
            assert_eq!(structure.keys(&prefs, apple), ["ctrl+alt+f"]);
        }
        prefs
            .overrides
            .entry(KeymapPreset::DevEco)
            .or_default()
            .insert("menu.file_structure".into(), String::new());
        for apple in [false, true] {
            assert!(structure.keys(&prefs, apple).is_empty());
        }
    }
}
