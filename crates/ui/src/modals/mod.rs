//! 模态弹窗模块：原地文件操作与 LSP 交互与核心向导/对比弹窗。

use nsh_core::prelude::*;
use std::{cell::Cell, rc::Rc};

/// Text inputs in one window report an active IME composition here so Escape
/// can be left to the input method instead of dismissing a layer behind it.
#[derive(Clone, Default)]
pub(crate) struct EscapeScope {
    composing: Rc<Cell<usize>>,
}

impl EscapeScope {
    pub(crate) fn composing(&self) -> bool {
        self.composing.get() > 0
    }
}

/// Gives the current window or dialog its own composition state.
pub(crate) fn provide_escape_scope() {
    provide_context(EscapeScope::default());
}

/// Reports the input's composition state to the nearest [`EscapeScope`].
pub(crate) fn track_input_composition(input: Input) -> Input {
    let Some(scope) = use_context::<EscapeScope>() else {
        return input;
    };
    let active = Rc::new(Cell::new(false));
    let cleanup_active = active.clone();
    let cleanup_scope = scope.clone();
    cleanup(move || {
        if cleanup_active.replace(false) {
            let count = cleanup_scope.composing.get();
            cleanup_scope.composing.set(count.saturating_sub(1));
        }
    });
    input.on_composition_change(move |event: &Composition| {
        let was = active.replace(event.composing);
        if was != event.composing {
            let count = scope.composing.get();
            scope.composing.set(if event.composing {
                count + 1
            } else {
                count.saturating_sub(1)
            });
        }
    })
}

pub(crate) fn is_open() -> bool {
    crate::projects::asking()
        || crate::store::arkdown_update_prompt_open()
        || crate::store::quick_popups_open()
        || crate::companion::visible()
        || crate::tips::is_open()
        || crate::welcome::samples::visible()
        || crate::welcome::recent::editing()
        || crate::store::dialog_open()
        || crate::store::scratch::dialog_open()
        || crate::store::tree_view::module_load_dialog_open()
        || crate::editor::navigation::is_open()
        || crate::store::navigation::mnemonic_open()
        || crate::store::navigation::recent_locations_open()
        || crate::store::navigation::recent_files_open()
        || crate::editor::close::is_open()
        || crate::store::format::encoding_reload_open()
        || crate::editor::pane::condition_open()
        || folders::is_open()
        || crate::store::migration::settings_open()
        || crate::panels::codescanner::config_open()
        || crate::windows::attach::is_open()
        || crate::windows::debug_targets::is_open()
        || crate::windows::troubleshoot::is_open()
        || crate::windows::wireless::is_open()
        || crate::windows::breakpoints::is_open()
        || crate::windows::evaluate::is_open()
        || crate::windows::debug_values::is_open()
        || crate::windows::debug_threads::is_open()
        || crate::windows::scaffold::is_open()
        || crate::store::transfer::is_open()
        || crate::windows::signing::is_open()
        || crate::plugins::dialog_open()
        || crate::store::dock::close_confirm_open()
        || crate::windows::launch::is_open()
        || crate::windows::layouts::is_open()
        || crate::windows::device::dialog_open()
        || crate::windows::inline_tool_open()
        || crate::windows::resources::is_open()
        || crate::store::kit::partners()
        || crate::maintenance::notice_open()
        || crate::plugins::diagnosis_open()
        || crate::windows::settings::mcp::approval_open()
        || crate::plugins::vcs::merge::listing()
        || crate::plugins::vcs::merge::prompting()
        || crate::plugins::vcs::merge::active()
        || crate::plugins::vcs::annotate::affected_open()
        || crate::plugins::vcs::workflows::visible()
        || crate::editor::templates::catalog_open()
        || crate::modals::reformat::is_open()
        || crate::modals::run_anything::is_open()
        || crate::store::refactor_preview_visible()
        || crate::store::undo_prompt_visible()
}

/// Bound to the modal's lifetime, including when an input owns focus.
/// Escape stays with an active input method composition.
pub(crate) fn dismiss_on_escape(close: impl Fn() + 'static) {
    let scope = use_context::<EscapeScope>();
    nsh_core::element::on_key_with(
        "escape",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            ..Default::default()
        },
        move |_| {
            if scope.as_ref().is_some_and(EscapeScope::composing) {
                return;
            }
            close();
        },
    );
}

pub(crate) mod cpp;
pub mod dialogs;
pub(crate) mod documentation;
pub mod entry;
pub(crate) mod file_structure;
pub(crate) mod folders;
pub(crate) mod loading;
pub mod lsp;
pub(crate) mod module_load;
pub(crate) mod navigation;
mod refactor;
pub mod reformat;
pub(crate) mod run_anything;
pub(crate) mod scratch;
mod templates;
pub use refactor::{refactor_dialog, refactor_preview_dialog, undo_dialog};
pub use templates::template_modal;

pub use dialogs::{clone_repo_modal, local_history_modal, new_project_modal};
pub(crate) use file_structure::file_structure_modal;
pub use lsp::{actions_popup, symbol_field, workspace_symbol_modal};
pub(crate) use navigation::{mnemonic_modal, recent_files_modal, recent_locations_modal};

#[cfg(test)]
pub(crate) mod tests;
