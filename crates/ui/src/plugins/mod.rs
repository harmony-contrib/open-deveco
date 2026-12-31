//! NSH view adapter for the host's immutable extension catalog.

pub(crate) mod annotations;
pub(crate) mod banners;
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
pub(crate) mod dock_tools;
pub(crate) mod project_view;
mod settings;
pub(crate) mod status_widgets;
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
    bind_shortcuts, command_menu, menu_items, open_everywhere, open_palette, open_search_classes,
    open_search_files, open_search_text,
};
pub(crate) use commands::{effective_shortcuts_for, effective_single_strokes};
pub(crate) use contributions::tool_windows;
pub(crate) use contributions::{
    file_icon, file_icon_sized, icon as plugin_icon, project_tree_icon, tree_chevron,
};
#[cfg(test)]
pub(crate) use controller::set_test_service;
pub(super) use controller::{
    app_owner, background_task, catalog, initialize, open_manager, workspace_changed,
};
pub(crate) use controller::{cancel_task, poll_host_events, refresh_catalog};
pub(super) use custom_editor::{editor_workspace, show_source};
pub(super) use editor::{
    EditorTarget, Target, byte_at, editor_menu, editor_menu_at, refactor_range, source_open,
    syntax_decoration, syntax_decoration_with_weight,
};
pub(super) use manager::{dialog_open, plugin_window};
pub(crate) use settings::settings_page as settings_plugin_page;
pub(crate) use settings::settings_tree;
pub(super) use settings::{settings_plugins, settings_themes};
pub(crate) use status_widgets::status_bar_widgets;

pub(crate) fn everywhere_open() -> bool {
    controller::ui_state().with_untracked(|s| {
        matches!(
            s.page,
            Some(controller::Page::Everywhere { .. } | controller::Page::Palette)
        )
    })
}
