//! LSP-compatible payloads returned by language provider hooks.

use serde::{Deserialize, Serialize};

/// Completion label and insertion. Optional fields use LSP values.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Completion {
    pub label: String,
    pub insert_text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub documentation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_text: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_text_edits: Vec<TextEdit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl Completion {
    pub fn new(label: impl Into<String>, insert_text: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            insert_text: insert_text.into(),
            ..Self::default()
        }
    }
}

/// Both coordinates are zero-based. Character counts UTF-16 code units.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

/// A half-open document range.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

#[derive(Clone, Copy, Debug)]
#[repr(u8)]
pub enum Severity {
    Error = 1,
    Warning = 2,
    Information = 3,
    Hint = 4,
}

impl Serialize for Severity {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(*self as u8)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Diagnostic {
    pub range: Range,
    pub severity: Severity,
    pub message: String,
}

/// A single replacement on the document supplied by the IDE.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextEdit {
    pub range: Range,
    pub new_text: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeActionCommand {
    pub command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arguments: Vec<serde_json::Value>,
}

/// A code action targeting the current document or authorized workspace documents.
#[derive(Clone, Debug, Default)]
pub struct CodeAction {
    pub title: String,
    pub kind: Option<String>,
    pub is_preferred: bool,
    pub edits: Vec<TextEdit>,
    pub workspace_edits: std::collections::BTreeMap<String, Vec<TextEdit>>,
    pub command: Option<CodeActionCommand>,
}

impl Serialize for CodeAction {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("title", &self.title)?;
        if let Some(kind) = &self.kind {
            map.serialize_entry("kind", kind)?;
        }
        map.serialize_entry("isPreferred", &self.is_preferred)?;
        if !self.workspace_edits.is_empty() {
            map.serialize_entry(
                "edit",
                &serde_json::json!({ "changes": self.workspace_edits }),
            )?;
        } else if !self.edits.is_empty() || self.command.is_none() {
            map.serialize_entry("edit", &workspace_edit(&self.edits))?;
        }
        if let Some(command) = &self.command {
            map.serialize_entry("command", command)?;
        }
        map.end()
    }
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignatureHelp {
    pub signatures: Vec<Signature>,
    pub active_signature: u32,
    pub active_parameter: u32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Signature {
    pub label: String,
    pub documentation: Option<String>,
    pub parameters: Vec<Parameter>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Parameter {
    pub label: String,
    pub documentation: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct InlayHint {
    pub position: Position,
    pub label: String,
    /// LSP kind, 1 for a type, 2 for a parameter.
    pub kind: Option<u8>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoldingRange {
    pub start_line: u32,
    pub end_line: u32,
    pub kind: Option<String>,
}

// The host rebinds this opaque identifier to its own path. No absolute
// filename, workspace URI or additional file capability crosses the ABI.
pub const CURRENT_DOCUMENT: &str = "open-deveco:current";

pub(crate) fn location(range: Range) -> Location {
    Location {
        uri: CURRENT_DOCUMENT.into(),
        range,
    }
}

pub(crate) fn workspace_edit(edits: &[TextEdit]) -> serde_json::Value {
    serde_json::json!({"changes": {(CURRENT_DOCUMENT): edits}})
}

pub(crate) fn request_range(request: &crate::Request) -> Result<Range, String> {
    Range::deserialize(&request.data["range"]).map_err(|error| format!("Invalid range: {error}"))
}

/// A semantic span in the supplied document. Offsets are UTF-8 bytes,
/// end-exclusive. Use a host syntax scope such as `keyword` or `function`.
#[derive(Clone, Debug, Serialize)]
pub struct SemanticToken {
    pub start: usize,
    pub end: usize,
    pub scope: String,
}

/// A symbol in the document outline. Positions are in UTF-16 code units.
/// `kind` is the LSP SymbolKind number (e.g. 12 for a function).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentSymbol {
    pub name: String,
    pub kind: u32,
    pub range: Range,
    pub selection_range: Range,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<DocumentSymbol>,
}

/// Snapshot of an authorized, open, same-language document. The URI is
/// opaque and valid only for this invocation. Never convert it to a path.
#[derive(Clone, Debug, Deserialize)]
pub struct WorkspaceDocument {
    pub uri: String,
    pub version: i64,
    pub text: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Location {
    pub uri: String,
    pub range: Range,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct WorkspaceEdit {
    /// One entry per opaque URI. The host verifies document revisions.
    pub changes: std::collections::BTreeMap<String, Vec<TextEdit>>,
}

pub(crate) fn workspace_documents(
    request: &mut crate::Request,
) -> Result<Vec<WorkspaceDocument>, String> {
    let Some(docs) = request.data.get_mut("workspaceDocuments") else {
        return Ok(Vec::new());
    };
    serde_json::from_value(docs.take()).map_err(|e| format!("Invalid workspace documents: {e}"))
}
