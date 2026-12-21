//! 工作区多标签编辑器与标签页交互模块。

mod breadcrumbs;
pub(crate) mod close;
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
mod smart;
pub(crate) mod status;
pub mod tab_menu;
pub(crate) mod templates;

pub use pane::editor_pane;

/// Activating a source tab should send the next keystroke to its editor.
/// Wait for the selected buffer (or a plugin's custom view) to mount.
pub(crate) fn activate_file(index: usize) {
    crate::store::select_file(index);
    crate::projects::after_render(move || {
        if crate::store::active_file_index() == Some(index) && crate::plugins::source_open() {
            editing::target().focus_source();
        }
    });
}

/// NSH editor positions count UTF-16 units within a line.
pub(crate) fn advance(position: &mut nsh_base::editor::EditorPosition, text: &str) {
    for ch in text.chars() {
        if ch == '\n' {
            position.line += 1;
            position.column = 0;
        } else {
            position.column += ch.len_utf16() as u32;
        }
    }
}
