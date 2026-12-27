//! Validation for executable and declarative UI extension points rendered by the IDE shell.
use crate::api::{
    Command, Extension,
    ui::{
        EditorBannerConfig, ProjectViewDecoratorConfig, SearchEverywhereConfig,
        StatusBarWidgetConfig, ToolWindowConfig, TreeProviderConfig,
    },
};
use serde::de::DeserializeOwned;

fn parse<T: DeserializeOwned>(ext: &Extension, point: &str) -> Result<T, String> {
    if !ext.executable {
        return Err(format!("{point} requires executable = true"));
    }
    serde_json::from_value(ext.config.clone()).map_err(|error| format!("Invalid {point}: {error}"))
}

fn parse_any<T: DeserializeOwned>(ext: &Extension, point: &str) -> Result<T, String> {
    serde_json::from_value(ext.config.clone()).map_err(|error| format!("Invalid {point}: {error}"))
}

pub(super) fn validate_decorator(ext: &Extension) -> Result<(), String> {
    if ext.point != "ui.projectViewDecorator" || ext.version != 1 {
        return Err("Unsupported project view decorator version".into());
    }
    parse::<ProjectViewDecoratorConfig>(ext, "ui.projectViewDecorator")?.validate()
}

pub(super) fn validate_tree_provider(ext: &Extension) -> Result<(), String> {
    if ext.point != "ui.treeProvider" || ext.version != 1 {
        return Err("Unsupported tree provider version".into());
    }
    parse::<TreeProviderConfig>(ext, "ui.treeProvider")?.validate()
}

pub(super) fn validate_search(ext: &Extension) -> Result<(), String> {
    if ext.point != "ui.searchEverywhere" || ext.version != 1 {
        return Err("Unsupported Search Everywhere contributor version".into());
    }
    parse::<SearchEverywhereConfig>(ext, "ui.searchEverywhere")?.validate()
}

pub(super) fn validate_tool_window(ext: &Extension, commands: &[Command]) -> Result<(), String> {
    if ext.point != "ui.toolWindow" || ext.version != 1 {
        return Err("Unsupported ui.toolWindow version".into());
    }
    let config = parse_any::<ToolWindowConfig>(ext, "ui.toolWindow")?;
    config.validate()?;
    for action in &config.header_actions {
        if !commands.iter().any(|cmd| cmd.id == action.command) {
            return Err(format!(
                "ui.toolWindow header action command must belong to plugin: {}",
                action.command
            ));
        }
    }
    Ok(())
}

pub(super) fn validate_status_bar_widget(
    ext: &Extension,
    commands: &[Command],
) -> Result<(), String> {
    if ext.point != "ui.statusBarWidget" || ext.version != 1 {
        return Err("Unsupported ui.statusBarWidget version".into());
    }
    let config = parse_any::<StatusBarWidgetConfig>(ext, "ui.statusBarWidget")?;
    config.validate()?;
    if !config.command.is_empty() && !commands.iter().any(|cmd| cmd.id == config.command) {
        return Err(format!(
            "ui.statusBarWidget command must belong to plugin: {}",
            config.command
        ));
    }
    Ok(())
}

pub(super) fn validate_editor_banner(ext: &Extension) -> Result<(), String> {
    if ext.point != "ui.editorBanner" || ext.version != 1 {
        return Err("Unsupported ui.editorBanner version".into());
    }
    parse::<EditorBannerConfig>(ext, "ui.editorBanner")?.validate()
}
