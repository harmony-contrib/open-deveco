//! Validation for executable UI extension points rendered by the IDE shell.
use crate::api::{
    Extension,
    ui::{ProjectViewDecoratorConfig, SearchEverywhereConfig, TreeProviderConfig},
};
use serde::de::DeserializeOwned;

fn parse<T: DeserializeOwned>(ext: &Extension, point: &str) -> Result<T, String> {
    if !ext.executable {
        return Err(format!("{point} requires executable = true"));
    }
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
