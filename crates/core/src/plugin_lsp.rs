//! Plugin-resolved language server lifecycle abstractions and rich `CodeLabel` DTOs.
//!
//! Decouples `open-deveco-lsp` and `open-deveco-plugin` in compliance with
//! `AGENTS.md` §2.2: `open-deveco-desktop` connects concrete implementations.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::plugin::Catalog;

/// Half-open UTF-8 byte range `[start, end)` within `CodeLabel::code` or rendered text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CodeLabelRange {
    pub start: u32,
    pub end: u32,
}

/// Styled segment inside a [`CodeLabel`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeLabelSpan {
    /// Byte slice referencing [`CodeLabel::code`].
    CodeRange(CodeLabelRange),
    /// Literal display fragment with an optional syntax highlight role (e.g. `"keyword"`).
    Literal {
        text: String,
        highlight_name: Option<String>,
    },
}

/// Rich structured label returned by a plugin for completion items or symbols.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeLabel {
    pub code: String,
    pub spans: Vec<CodeLabelSpan>,
    pub filter_range: CodeLabelRange,
}

fn floor_char_boundary(s: &str, idx: usize) -> usize {
    let mut at = idx.min(s.len());
    while at > 0 && !s.is_char_boundary(at) {
        at -= 1;
    }
    at
}

impl CodeLabel {
    /// Resolve all spans into contiguous `(fragment, optional_highlight_name)` pairs.
    ///
    /// Out-of-bounds or mid-codepoint offsets are safely clamped to UTF-8 boundaries.
    pub fn rendered_spans(&self) -> Vec<(String, Option<String>)> {
        if self.spans.is_empty() {
            if self.code.is_empty() {
                return Vec::new();
            }
            return vec![(self.code.clone(), None)];
        }
        let mut out = Vec::with_capacity(self.spans.len());
        for span in &self.spans {
            match span {
                CodeLabelSpan::CodeRange(range) => {
                    let start = floor_char_boundary(&self.code, range.start as usize);
                    let end = floor_char_boundary(&self.code, range.end as usize);
                    if start < end {
                        out.push((self.code[start..end].to_owned(), None));
                    }
                }
                CodeLabelSpan::Literal {
                    text,
                    highlight_name,
                } => {
                    if !text.is_empty() {
                        out.push((text.clone(), highlight_name.clone()));
                    }
                }
            }
        }
        out
    }

    /// Plain display text produced by concatenating all rendered spans.
    pub fn text(&self) -> String {
        let spans = self.rendered_spans();
        let mut out = String::new();
        for (fragment, _) in spans {
            out.push_str(&fragment);
        }
        out
    }

    /// Slice of [`Self::text`] covered by [`Self::filter_range`] for fuzzy matching.
    pub fn filter_text(&self) -> Option<String> {
        let rendered = self.text();
        if rendered.is_empty() {
            return None;
        }
        let start = floor_char_boundary(&rendered, self.filter_range.start as usize);
        let end = floor_char_boundary(&rendered, self.filter_range.end as usize);
        (start < end).then(|| rendered[start..end].to_owned())
    }
}

/// Installation/update state emitted by a plugin language server resolver.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginLspInstallationStatus {
    #[default]
    None,
    CheckingForUpdate,
    Downloading,
    Failed(String),
}

/// Resolved external command used to launch a plugin-managed language server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginLspCommand {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// Declarative binding between an installed plugin and one shared language server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginLspServerSpec {
    pub plugin_id: String,
    pub server_name: String,
    pub display_name: String,
    pub languages: Vec<String>,
    pub language_ids: BTreeMap<String, String>,
    pub code_action_kinds: Option<Vec<String>>,
}

impl PluginLspServerSpec {
    /// Resolve any explicit `language_ids` override for `language_name` / `language_id`
    /// (e.g. mapping `"Vue"` -> `"vue"` or `"TSX"` -> `"typescriptreact"`).
    pub fn wire_language_id<'a>(
        &'a self,
        language_name: Option<&str>,
        language_id: Option<&str>,
        fallback: &'a str,
    ) -> &'a str {
        for candidate in [language_name, language_id].into_iter().flatten() {
            if let Some(mapped) = self.language_ids.get(candidate)
                && !mapped.is_empty()
            {
                return mapped.as_str();
            }
            if let Some((_, mapped)) = self
                .language_ids
                .iter()
                .find(|(k, v)| k.eq_ignore_ascii_case(candidate) && !v.is_empty())
            {
                return mapped.as_str();
            }
        }
        fallback
    }
}

/// Completion item kind forwarded to [`PluginLspProvider::labels_for_completions`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PluginLspCompletionKind {
    Text,
    Method,
    Function,
    Constructor,
    Field,
    Variable,
    Class,
    Interface,
    Module,
    Property,
    Unit,
    Value,
    Enum,
    Keyword,
    Snippet,
    Color,
    File,
    Reference,
    Folder,
    EnumMember,
    Constant,
    Struct,
    Event,
    Operator,
    TypeParameter,
    Other(i32),
}

/// Completion insert text mode forwarded to [`PluginLspProvider::labels_for_completions`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PluginLspInsertTextFormat {
    PlainText,
    Snippet,
    Other(i32),
}

/// LSP `CompletionItemLabelDetails` forwarded to [`PluginLspProvider::labels_for_completions`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginLspCompletionLabelDetails {
    pub detail: Option<String>,
    pub description: Option<String>,
}

/// Completion item descriptor sent across the plugin LSP boundary for `CodeLabel` styling.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginLspCompletion {
    pub label: String,
    pub label_details: Option<PluginLspCompletionLabelDetails>,
    pub detail: Option<String>,
    pub kind: Option<PluginLspCompletionKind>,
    pub insert_text_format: Option<PluginLspInsertTextFormat>,
}

/// LSP `SymbolKind` forwarded to [`PluginLspProvider::labels_for_symbols`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PluginLspSymbolKind {
    #[default]
    File,
    Module,
    Namespace,
    Package,
    Class,
    Method,
    Property,
    Field,
    Constructor,
    Enum,
    Interface,
    Function,
    Variable,
    Constant,
    String,
    Number,
    Boolean,
    Array,
    Object,
    Key,
    Null,
    EnumMember,
    Struct,
    Event,
    Operator,
    TypeParameter,
    Other(i32),
}

/// Workspace or outline symbol descriptor sent across the plugin LSP boundary for `CodeLabel` styling.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginLspSymbol {
    pub kind: PluginLspSymbolKind,
    pub name: String,
    pub container_name: Option<String>,
}

/// Input target for [`PluginLspProvider::format_code_label`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginLspLabelTarget {
    Completion(PluginLspCompletion),
    Symbol(PluginLspSymbol),
}

/// Status callback notified with `(plugin_id, server_name, status)`.
pub type PluginLspStatusListener =
    Arc<dyn Fn(&str, &str, &PluginLspInstallationStatus) + Send + Sync>;

/// Unified abstraction bridging `crates/lsp` with Zed Wasm extensions and native Open-DevEco plugins.
pub trait PluginLspProvider: Send + Sync {
    /// Language server descriptors declared by currently active, authorized plugins in `catalog`.
    fn language_servers(&self, _catalog: &Catalog) -> Vec<PluginLspServerSpec> {
        Vec::new()
    }

    /// Resolve launch executable, arguments, and environment for `(plugin_id, server_name)`.
    fn resolve_command(
        &self,
        _plugin_id: &str,
        _server_name: &str,
        _workspace_root: &Path,
    ) -> Result<PluginLspCommand, String> {
        Err("Plugin LSP command resolution is unavailable".into())
    }

    /// Initial JSON options passed in LSP `initialize.initializationOptions`.
    fn initialization_options(
        &self,
        _plugin_id: &str,
        _server_name: &str,
        _workspace_root: &Path,
    ) -> Result<Option<Value>, String> {
        Ok(None)
    }

    /// Dynamic workspace configuration returned in response to LSP `workspace/configuration`.
    fn workspace_configuration(
        &self,
        _plugin_id: &str,
        _server_name: &str,
        _workspace_root: &Path,
    ) -> Result<Option<Value>, String> {
        Ok(None)
    }

    /// Optional JSON schema describing `initializationOptions`.
    fn initialization_options_schema(
        &self,
        _plugin_id: &str,
        _server_name: &str,
        _workspace_root: &Path,
    ) -> Result<Option<Value>, String> {
        Ok(None)
    }

    /// Optional JSON schema describing `workspace/configuration`.
    fn workspace_configuration_schema(
        &self,
        _plugin_id: &str,
        _server_name: &str,
        _workspace_root: &Path,
    ) -> Result<Option<Value>, String> {
        Ok(None)
    }

    /// Declared `language_ids` overrides (`language_name -> wire_language_id`) for a server.
    fn language_ids(&self, _plugin_id: &str, _server_name: &str) -> BTreeMap<String, String> {
        BTreeMap::new()
    }

    /// Declared `code_action_kinds` allow-list for a server (`None` accepts all kinds).
    fn code_action_kinds(&self, _plugin_id: &str, _server_name: &str) -> Option<Vec<String>> {
        None
    }

    /// Batch-format completion items into rich [`CodeLabel`] descriptions.
    fn labels_for_completions(
        &self,
        _plugin_id: &str,
        _server_name: &str,
        completions: &[PluginLspCompletion],
    ) -> Result<Vec<Option<CodeLabel>>, String> {
        Ok(vec![None; completions.len()])
    }

    /// Batch-format workspace or document symbols into rich [`CodeLabel`] descriptions.
    fn labels_for_symbols(
        &self,
        _plugin_id: &str,
        _server_name: &str,
        symbols: &[PluginLspSymbol],
    ) -> Result<Vec<Option<CodeLabel>>, String> {
        Ok(vec![None; symbols.len()])
    }

    /// Format a single completion item or symbol into a [`CodeLabel`].
    fn format_code_label(
        &self,
        plugin_id: &str,
        server_name: &str,
        target: PluginLspLabelTarget,
    ) -> Result<Option<CodeLabel>, String> {
        match target {
            PluginLspLabelTarget::Completion(item) => Ok(self
                .labels_for_completions(plugin_id, server_name, &[item])?
                .into_iter()
                .next()
                .flatten()),
            PluginLspLabelTarget::Symbol(symbol) => Ok(self
                .labels_for_symbols(plugin_id, server_name, &[symbol])?
                .into_iter()
                .next()
                .flatten()),
        }
    }

    /// Subscribe to real-time language server installation/update status transitions.
    fn subscribe_status(&self, _listener: PluginLspStatusListener) {}
}

/// Default no-op [`PluginLspProvider`] used in headless or plugin-free hosts.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoPluginLspProvider;

impl PluginLspProvider for NoPluginLspProvider {}

/// Deep-merge JSON `overlay` onto `base` following Zed's `additional_*` settings merge rules.
pub fn merge_json_values(base: &mut Value, overlay: Value) {
    match (base, overlay) {
        (_, Value::Null) => {}
        (Value::Object(base_map), Value::Object(overlay_map)) => {
            for (k, v) in overlay_map {
                match base_map.get_mut(&k) {
                    Some(existing) if existing.is_object() && v.is_object() => {
                        merge_json_values(existing, v);
                    }
                    _ if !v.is_null() => {
                        base_map.insert(k, v);
                    }
                    _ => {}
                }
            }
        }
        (dst, src) => *dst = src,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_label_resolves_utf8_spans_and_filter_range_safely() {
        let label = CodeLabel {
            code: "fn 挨拶(name: &str) -> bool {}".into(),
            spans: vec![
                CodeLabelSpan::Literal {
                    text: "fn ".into(),
                    highlight_name: Some("keyword".into()),
                },
                CodeLabelSpan::CodeRange(CodeLabelRange { start: 3, end: 21 }),
                CodeLabelSpan::Literal {
                    text: " -> bool".into(),
                    highlight_name: Some("type".into()),
                },
            ],
            filter_range: CodeLabelRange { start: 3, end: 9 },
        };
        assert_eq!(label.text(), "fn 挨拶(name: &str) -> bool");
        assert_eq!(label.filter_text().as_deref(), Some("挨拶"));

        let out_of_bounds = CodeLabel {
            code: "a🎉b".into(),
            spans: vec![CodeLabelSpan::CodeRange(CodeLabelRange {
                start: 2,
                end: 99,
            })],
            filter_range: CodeLabelRange { start: 10, end: 5 },
        };
        assert_eq!(out_of_bounds.text(), "🎉b");
        assert_eq!(out_of_bounds.filter_text(), None);
    }

    #[test]
    fn merge_json_values_merges_nested_objects_and_preserves_siblings() {
        let mut base = serde_json::json!({
            "formatter": { "indent": 2, "align": true },
            "keep": "yes"
        });
        merge_json_values(
            &mut base,
            serde_json::json!({
                "formatter": { "indent": 4, "columnWidth": 100 },
                "extra": [1, 2]
            }),
        );
        assert_eq!(
            base,
            serde_json::json!({
                "formatter": { "indent": 4, "align": true, "columnWidth": 100 },
                "keep": "yes",
                "extra": [1, 2]
            })
        );
    }

    #[test]
    fn server_spec_wire_language_id_matches_name_and_case_insensitively() {
        let spec = PluginLspServerSpec {
            plugin_id: "web".into(),
            server_name: "vtsls".into(),
            display_name: "vtsls".into(),
            languages: vec!["TypeScript".into(), "Vue".into()],
            language_ids: BTreeMap::from([
                ("Vue".into(), "vue".into()),
                ("TSX".into(), "typescriptreact".into()),
            ]),
            code_action_kinds: None,
        };
        assert_eq!(spec.wire_language_id(Some("Vue"), None, "txt"), "vue");
        assert_eq!(
            spec.wire_language_id(None, Some("tsx"), "txt"),
            "typescriptreact"
        );
        assert_eq!(spec.wire_language_id(Some("Rust"), None, "rust"), "rust");
    }
}
