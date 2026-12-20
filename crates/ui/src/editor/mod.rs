//! 工作区多标签编辑器与标签页交互模块。

mod breadcrumbs;
pub(crate) mod compare;
pub(crate) mod editing;
pub(crate) mod find;
pub(crate) mod group_tabs;
pub(crate) mod gutter;
pub(crate) mod manifest;
pub(crate) mod markdown;
pub mod media;
pub(crate) mod navigation;
mod package;
pub mod pane;
pub(crate) mod status;
pub mod tab_menu;

pub use pane::editor_pane;

/// Activating a source tab should send the next keystroke to its editor.
/// Wait for the selected buffer (or a plugin's custom view) to mount.
pub(crate) fn activate_file(index: usize) {
    crate::store::select_file(index);
    nsh_core::element::after_render(move || {
        if crate::store::active_file_index() == Some(index) && crate::plugins::source_open() {
            editing::target().focus_source();
        }
    });
}
