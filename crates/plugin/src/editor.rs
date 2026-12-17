//! Validate custom text editor registrations and their request/response boundary.
use crate::{
    PluginManifest,
    api::{Extension, Request, Response},
    package::valid_id,
};
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
struct Editor {
    title: String,
    #[serde(default)]
    extensions: Vec<String>,
    #[serde(default)]
    filenames: Vec<String>,
    #[serde(default)]
    editable: bool,
}

impl Editor {
    fn parse(ext: &Extension) -> Result<Self, String> {
        let config: Self = serde_json::from_value(ext.config.clone())
            .map_err(|e| format!("Invalid ui.editor: {e}"))?;
        if !ext.executable
            || config.title.trim().is_empty()
            || (config.extensions.is_empty() && config.filenames.is_empty())
            || config
                .extensions
                .iter()
                .any(|s| !valid_id(s) || s.contains('.'))
            || config
                .filenames
                .iter()
                .any(|s| s.is_empty() || s.contains(['/', '\\']))
        {
            return Err("ui.editor needs an executable, title and valid file selectors".into());
        }
        Ok(config)
    }
}

pub(super) fn validate(
    ext: &Extension,
    require: impl Fn(&str) -> Result<(), String>,
) -> Result<(), String> {
    let config = Editor::parse(ext)?;
    require("editor.read-document")?;
    if config.editable {
        require("editor.edit-document")?;
    }
    Ok(())
}

/// Return whether the editor may replace this document in this response.
pub(super) fn authorize(manifest: &PluginManifest, req: &mut Request) -> Result<bool, String> {
    let ext = manifest
        .extensions
        .iter()
        .find(|ext| ext.id == req.command && ext.point == "ui.editor" && ext.version == 1)
        .ok_or("Unknown editor")?;
    let editor = Editor::parse(ext)?;
    let suffix = Path::new(&req.target).extension().and_then(|s| s.to_str());
    if req.target.contains(['/', '\\'])
        || !(editor.filenames.contains(&req.target)
            || editor
                .extensions
                .iter()
                .any(|s| suffix.is_some_and(|ext| s.eq_ignore_ascii_case(ext))))
    {
        return Err("Editor does not match this file".into());
    }
    req.selection.clear();
    let submit = match req.data["event"].as_str() {
        Some("open" | "refresh") => false,
        Some("submit") => true,
        Some("close") => {
            req.text.clear();
            req.data = serde_json::json!({"event":"close"});
            return Ok(false);
        }
        _ => return Err("Unknown editor event".into()),
    };
    let action = req.data["action"].as_str().unwrap_or_default();
    if (submit || !action.is_empty()) && !manifest.commands.iter().any(|cmd| cmd.id == action) {
        return Err("Unknown editor action".into());
    }
    let panel = &req.data["panel"];
    if (submit || !panel.is_null()) && panel["id"].as_str() != Some(&req.command) {
        return Err("Mismatched editor panel".into());
    }
    Ok(submit && editor.editable && req.data["read_only"] == false)
}

pub(super) fn check_reply(reply: &Response, editable: bool) -> Result<(), String> {
    if let Some(editor) = reply.data.get("editor")
        && (!editable || !editor["text"].is_string())
    {
        return Err("Document replacement is not permitted for this editor event".into());
    }
    Ok(())
}
