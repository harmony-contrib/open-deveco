//! 工作区内轻量操作模态弹窗（重命名、新建文件/目录、删除确认）。

pub mod entry;

pub use entry::{delete_confirm_modal, new_entry_modal, rename_modal};
