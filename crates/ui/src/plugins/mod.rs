//! NSH view adapter for the host's immutable extension catalog.

pub(crate) mod annotations;
mod commands;
mod diagnosis;
pub(super) use diagnosis::{
    is_open as diagnosis_open, plugin_window as diagnosis_window, show as show_diagnosis,
};
mod contributions;
mod controller;
mod custom_editor;
mod editor;
mod events;
pub(crate) use events::{build_finished, build_started, debug_event, saved};
mod form;
mod manager;
mod marketplace;
mod search;
pub(crate) use search::score as fuzzy_score;
pub(crate) mod project_view;
mod settings;
pub(crate) mod template_wizard;
pub(crate) mod templates;
mod tools;
mod v2;
pub(crate) mod vcs;
pub(super) use tools::{
    PluginMenuEntry, main_menu, main_menu_entries, menu_revision, native_tools,
};

pub(crate) use commands::run_from_notification as run_command;
pub(super) use commands::{
    bind_shortcuts, command_menu, menu_items, open_everywhere, open_palette,
};
pub(crate) use commands::{effective_shortcuts_for, effective_single_strokes};
pub(crate) use contributions::{
    file_icon, file_icon_sized, project_tree_icon, tool_windows, tree_chevron,
};
pub(super) use controller::{
    app_owner, background_task, catalog, initialize, open_manager, refresh_catalog,
    workspace_changed,
};
pub(crate) use controller::{cancel_task, poll_host_events};
pub(super) use custom_editor::{editor_workspace, show_source};
pub(super) use editor::{
    EditorTarget, Target, byte_at, editor_menu, editor_menu_at, refactor_range, source_open,
    syntax_decoration,
};
pub(super) use manager::{dialog_open, plugin_window};
pub(crate) use settings::settings_page as settings_plugin_page;
pub(crate) use settings::settings_tree;
pub(super) use settings::{settings_plugins, settings_themes};

pub(crate) fn everywhere_open() -> bool {
    controller::ui_state().with_untracked(|s| {
        matches!(
            s.page,
            Some(controller::Page::Everywhere | controller::Page::Palette)
        )
    })
}
