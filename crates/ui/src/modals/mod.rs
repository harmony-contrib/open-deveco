//! 模态弹窗模块：轻量文件操作（重命名、新建文件/目录、删除确认）、LSP 交互弹窗与核心向导/对比弹窗。

pub mod dialogs;
pub mod entry;
pub mod lsp;
mod refactor;
pub use refactor::refactor_dialog;

pub use dialogs::{clone_repo_modal, git_modal, local_history_modal, new_project_modal};
pub use entry::{delete_confirm_modal, new_entry_modal, rename_modal};
pub use lsp::{code_actions_modal, rename_symbol_modal, workspace_symbol_modal};
