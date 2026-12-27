//! Only opted-in documents can generate editor overlays. Commands are resolved
//! against the producing package and checked again at the point of execution.
use crate::{
    PluginManifest,
    api::{Extension, Request, Response, ui::RichAnnotation},
    package::valid_id,
};
use serde::Deserialize;
use std::path::Path;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Selector {
    extensions: Vec<String>,
    filenames: Vec<String>,
}

fn filename(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && !s.contains(['/', '\\', '\0', ':'])
        && !matches!(s, "." | "..")
}

fn selector(ext: &Extension) -> Result<Selector, String> {
    serde_json::from_value(ext.config.clone())
        .map_err(|e| format!("Invalid ui.editorAnnotations: {e}"))
}

pub(super) fn validate(ext: &Extension) -> Result<(), String> {
    let filter = selector(ext)?;
    if !ext.executable
        || ext.version != 1
        || !(1..=128).contains(&(filter.extensions.len() + filter.filenames.len()))
        || filter
            .extensions
            .iter()
            .any(|s| !valid_id(s) || s.contains('.'))
        || filter.filenames.iter().any(|s| !filename(s))
    {
        return Err("ui.editorAnnotations needs an executable and explicit file selectors".into());
    }
    Ok(())
}

pub(super) fn authorize(ext: &Extension, req: &mut Request) -> Result<(), String> {
    let filter = selector(ext)?;
    let suffix = Path::new(&req.target).extension().and_then(|s| s.to_str());
    if !filename(&req.target)
        || req.text.len() > 512 * 1024
        || !(filter.filenames.contains(&req.target)
            || filter
                .extensions
                .iter()
                .any(|s| suffix.is_some_and(|v| v.eq_ignore_ascii_case(s))))
    {
        return Err("Invalid or unmatched annotation document".into());
    }
    req.data = serde_json::json!({"point":"ui.editorAnnotations"});
    Ok(())
}

pub(super) fn check_reply(
    manifest: &PluginManifest,
    text: &str,
    reply: &Response,
) -> Result<(), String> {
    let values = reply.data["annotations"]
        .as_array()
        .filter(|v| v.len() <= 256)
        .ok_or("Expected at most 256 annotations")?;
    let lines: Vec<_> = text.split('\n').collect();
    let valid = |line: u32, col: u32| {
        let Some(s) = lines.get(line as usize) else {
            return false;
        };
        let mut n = 0;
        for c in s.trim_end_matches('\r').chars() {
            if n >= col {
                break;
            }
            n += c.len_utf16() as u32;
        }
        n == col
    };
    for v in values {
        let a: RichAnnotation = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
        a.validate_fields()?;
        let point_ok = a.kind != "decoration" || a.virtual_text.is_some();
        let range = match (a.end_line, a.end_column) {
            (Some(l), Some(c)) if a.kind == "gutter" || a.virtual_text.is_some() => {
                (l, c) >= (a.line, a.column) && valid(l, c)
            }
            (Some(l), Some(c)) => (l, c) > (a.line, a.column) && valid(l, c),
            (None, None) => point_ok,
            _ => false,
        };
        if !valid(a.line, a.column)
            || !range
            || !a.command.is_empty() && !manifest.commands.iter().any(|cmd| cmd.id == a.command)
        {
            return Err("Invalid annotation location, range, or command".into());
        }
    }
    Ok(())
}
