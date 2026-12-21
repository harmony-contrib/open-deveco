//! Once-per-generation compilation of snippet resources.

use std::sync::{Arc, OnceLock};

use open_deveco_core::{CompletionItem, CompletionKind, plugin::Language};
use serde_json::Value;

use super::PluginLanguages;

#[derive(Default)]
pub(super) struct Assets {
    generation: u64,
    snippets: OnceLock<Vec<CompletionItem>>,
}

impl PluginLanguages {
    pub(super) fn assets(&self, id: &str, generation: u64) -> Arc<Assets> {
        let mut cache = self.assets.write().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache.get(id).filter(|entry| entry.generation == generation) {
            return hit.clone();
        }
        let assets = Arc::new(Assets {
            generation,
            ..Default::default()
        });
        cache.insert(id.into(), assets.clone());
        assets
    }
}

impl Assets {
    pub(super) fn snippets(&self, language: &Language) -> &[CompletionItem] {
        self.snippets.get_or_init(|| {
            parse_snippets(language).unwrap_or_else(|error| {
                log::warn!("Invalid snippet file for {}: {error}", language.id);
                Vec::new()
            })
        })
    }
}

fn strings(value: &Value) -> Result<Vec<&str>, String> {
    if let Some(one) = value.as_str() {
        return Ok(vec![one]);
    }
    value
        .as_array()
        .ok_or("expected a string or string array")?
        .iter()
        .map(|item| item.as_str().ok_or_else(|| "expected a string".to_owned()))
        .collect()
}

fn parse_snippets(language: &Language) -> Result<Vec<CompletionItem>, String> {
    let source: Value =
        serde_json::from_str(&language.snippet_source).map_err(|e| e.to_string())?;
    let mut output = Vec::new();
    let mut bytes = 0;
    for (name, entry) in source.as_object().ok_or("expected a snippet map")? {
        if let Some(scope) = entry["scope"].as_str()
            && !scope.is_empty()
            && !scope.split(',').any(|s| s.trim() == language.id)
        {
            continue;
        }
        let body = strings(&entry["body"])?.join("\n");
        let description = entry
            .get("description")
            .map(strings)
            .transpose()?
            .map(|lines| lines.join("\n"));
        let prefixes = match entry.get("prefix") {
            Some(value) => strings(value)?,
            None => vec![name.as_str()],
        };
        for prefix in prefixes {
            if prefix.is_empty() || prefix.len() > 256 || prefix.chars().any(char::is_control) {
                return Err("invalid snippet prefix".into());
            }
            if language.snippets.contains_key(prefix) {
                continue;
            }
            bytes += body.len()
                + prefix.len()
                + name.len()
                + description.as_ref().map_or(0, String::len);
            if bytes > 1024 * 1024 || output.len() >= 2048 {
                return Err("snippet expansion limit exceeded".into());
            }
            output.push(CompletionItem {
                additional_text_edits: Vec::new(),
                resolve_id: None,
                label: prefix.into(),
                kind: CompletionKind::Snippet,
                insert_text: Some(body.clone()),
                detail: Some(name.clone()),
                documentation: description.clone(),
                range: None,
                filter_text: None,
                sort_text: None,
            });
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vscode_snippets_preserve_tab_stops_and_filter_mismatched_scopes() {
        let language=Language{
            id:"demo".into(),
            snippet_source:serde_json::json!({
                "Loop":{"prefix":["for","each"],"scope":"demo,other","body":["for ${1:x} {","  $0","}"],"description":["Loop","Body"]},
                "Private":{"prefix":"other","scope":"other","body":"xyz"}
            }).to_string(),..Default::default()
        };
        let snippets = parse_snippets(&language).unwrap();
        assert_eq!(snippets.len(), 2);
        assert_eq!(snippets[1].label, "each");
        assert_eq!(
            snippets[1].insert_text.as_deref(),
            Some("for ${1:x} {\n  $0\n}")
        );
        assert_eq!(snippets[1].documentation.as_deref(), Some("Loop\nBody"));
    }
}
