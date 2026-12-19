//! 模态弹窗模块：轻量文件操作（重命名、新建文件/目录、删除确认）、LSP 交互弹窗与核心向导/对比弹窗。

pub(crate) fn is_open() -> bool {
    crate::projects::asking()
        || crate::welcome::samples::visible()
        || crate::welcome::recent::editing()
        || crate::store::dialog_open()
        || crate::editor::navigation::is_open()
        || folders::is_open()
        || crate::windows::attach::is_open()
        || crate::windows::breakpoints::is_open()
        || crate::windows::scaffold::is_open()
        || crate::windows::signing::is_open()
        || crate::plugins::dialog_open()
        || crate::plugins::vcs::merge::active()
}

/// Bound to the modal's lifetime, including when an input owns focus.
pub(crate) fn dismiss_on_escape(close: fn()) {
    nsh_core::element::on_key_with(
        "escape",
        nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            ..Default::default()
        },
        move |_| close(),
    );
}

pub mod dialogs;
pub mod entry;
pub(crate) mod folders;
pub mod lsp;
mod refactor;
pub use refactor::refactor_dialog;

pub use dialogs::{clone_repo_modal, local_history_modal, new_project_modal};
pub use entry::{delete_confirm_modal, new_entry_modal, rename_modal};
pub use lsp::{code_actions_modal, rename_symbol_modal, workspace_symbol_modal};
