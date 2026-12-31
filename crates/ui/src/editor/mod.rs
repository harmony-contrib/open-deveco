//! 工作区多标签编辑器与标签页交互模块。

pub(crate) mod annotate;
pub(crate) mod banner;
mod breadcrumbs;
pub(crate) mod close;
pub(crate) mod compare;
pub(crate) mod conflict;
pub(crate) mod editing;
pub(crate) mod encoding_conflict;
pub(crate) mod find;
pub(crate) mod group_tabs;
pub(crate) mod gutter;
pub(crate) mod inspection;
pub(crate) mod manifest;
pub(crate) mod markdown;
pub mod media;
pub(crate) mod navigation;
pub(crate) mod overview;
mod package;
pub mod pane;
pub(crate) mod reload;
mod smart;
pub(crate) mod status;
pub mod tab_menu;
pub(crate) mod templates;
pub(crate) mod typography;

pub use pane::editor_pane;
pub(crate) use typography::{CodeViewTypography, PaneEditorTypography, code_label_style};

/// Non-source tabs cover the editor without discarding its selection or undo stack.
pub(crate) fn covered(split: impl Into<crate::store::GroupId>) -> bool {
    let split = split.into();
    let legacy = match split.index() {
        0 => false,
        1 => true,
        _ => return false,
    };
    crate::plugins::vcs::diff_tabs::visible(legacy)
        || crate::windows::resources::string_tabs::visible(legacy)
        || compare::visible(legacy)
}

pub(crate) fn covered_active() -> bool {
    let group = crate::store::focused_group();
    let legacy = !group.is_primary();
    crate::plugins::vcs::diff_tabs::focused()
        || crate::windows::resources::string_tabs::visible(legacy)
        || compare::focused()
}

fn focus_activated_file(index: usize) {
    crate::projects::after_render(move || {
        if crate::store::active_file_index() == Some(index) && crate::plugins::source_open() {
            editing::target().focus_source();
        }
    });
}

/// Activating a source tab should send the next keystroke to its editor.
/// Wait for the selected buffer (or a plugin's custom view) to mount.
pub(crate) fn activate_file(index: usize) {
    crate::store::select_file(index);
    focus_activated_file(index);
}

/// Switch to an already-open tab in the group that owns it without
/// copying exclusive tabs across split panes.
pub(crate) fn activate_open_tab(index: usize) {
    crate::store::select_open_tab(index);
    focus_activated_file(index);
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
