//! Read-only Code Vision and paired ranges. Organize Imports accepts edits to
//! the requested document only. Commands and resource operations stay opaque.
use super::*;
use open_deveco_core::{
    CodeLens, DocumentHighlight, HighlightKind, LensAction, LinkedEditingRanges,
};

#[derive(Default)]
pub(super) struct Features {
    implementation: bool,
    highlight: bool,
    linked: bool,
    lenses: bool,
    resolve: bool,
    organize: bool,
    pub(super) resolve_action: bool,
}

impl Features {
    pub(super) fn new(c: &Value) -> Self {
        let supports = |key: &str| c[key] == true || c[key].is_object();
        let actions = &c["codeActionProvider"];
        Self {
            implementation: supports("implementationProvider"),
            highlight: supports("documentHighlightProvider"),
            linked: supports("linkedEditingRangeProvider"),
            lenses: supports("codeLensProvider"),
            resolve: c["codeLensProvider"]["resolveProvider"] == true,
            organize: supports("codeActionProvider")
                && actions["codeActionKinds"].as_array().is_none_or(|kinds| {
                    kinds.iter().any(|kind| {
                        matches!(kind.as_str(), Some("source" | "source.organizeImports"))
                    })
                }),
            resolve_action: actions["resolveProvider"] == true,
        }
    }
}

fn at(path: &Path, pos: TextPosition) -> Value {
    json!({"textDocument":{"uri":path_to_uri(path)},"position":{"line":pos.line,"character":pos.column}})
}

fn highlights(value: &Value) -> Vec<DocumentHighlight> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let range = parse_range_value(&item["range"])?;
            let kind = match item["kind"].as_u64() {
                Some(2) => HighlightKind::Read,
                Some(3) => HighlightKind::Write,
                _ => HighlightKind::Text,
            };
            Some(DocumentHighlight { range, kind })
        })
        .collect()
}

fn linked(text: &str, value: &Value) -> Option<LinkedEditingRanges> {
    let mut ranges = value["ranges"]
        .as_array()?
        .iter()
        .map(parse_range_value)
        .collect::<Option<Vec<_>>>()?;
    if ranges.len() < 2 {
        return None;
    }
    ranges.sort_by_key(|r| (r.start.line, r.start.column));
    let spans = TextRange::byte_ranges(text, ranges.iter().copied()).ok()?;
    if spans[0].is_empty()
        || spans
            .iter()
            .any(|r| text[r.clone()] != text[spans[0].clone()])
    {
        return None;
    }
    Some(LinkedEditingRanges {
        ranges,
        word_pattern: value["wordPattern"].as_str().map(str::to_owned),
    })
}

fn lens(item: &Value) -> Option<CodeLens> {
    let range = parse_range_value(&item["range"])?;
    let title = item["command"]["title"].as_str()?.trim();
    if title.is_empty() {
        return None;
    }
    let action = match title.split_once(' ') {
        Some((n, "reference" | "references" | "usage" | "usages")) => {
            LensAction::References(n.parse().ok()?)
        }
        Some((n, "implementation" | "implementations")) => {
            LensAction::Implementations(n.parse().ok()?)
        }
        _ => LensAction::Information(title.to_owned()),
    };
    Some(CodeLens {
        range,
        display_line: None,
        action,
        targets: None,
    })
}

const ORGANIZE: &str = "source.organizeImports";
fn import_params(path: &Path, text: &str) -> Value {
    let line = text.bytes().filter(|b| *b == b'\n').count();
    let end = text
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .trim_end_matches('\r')
        .encode_utf16()
        .count();
    json!({"textDocument":{"uri":path_to_uri(path)},"range":{"start":{"line":0,"character":0},"end":{"line":line,"character":end}},"context":{"diagnostics":[],"only":[ORGANIZE],"triggerKind":1}})
}

fn imports(path: &Path, text: &str, version: Option<i64>, edit: &Value) -> CoreResult<String> {
    let invalid =
        || CoreError::InvalidInput("Organize Imports requires a single document edit".into());
    let matches = |uri: &str| {
        uri.starts_with("file://") && path_to_uri(&uri_to_path(uri)) == path_to_uri(path)
    };
    let entries = match (edit.get("changes"), edit.get("documentChanges")) {
        (Some(changes), None) => {
            let changes = changes.as_object().ok_or_else(invalid)?;
            let (uri, items) = changes.iter().next().ok_or_else(invalid)?;
            if changes.len() != 1 || !matches(uri) {
                return Err(invalid());
            }
            items
        }
        (None, Some(changes)) => {
            let [doc] = changes.as_array().ok_or_else(invalid)?.as_slice() else {
                return Err(invalid());
            };
            let uri = doc["textDocument"]["uri"].as_str().ok_or_else(invalid)?;
            if doc.get("kind").is_some() || !matches(uri) {
                return Err(invalid());
            }
            let revision = &doc["textDocument"]["version"];
            if !revision.is_null() && (version.is_none() || revision.as_i64() != version) {
                return Err(invalid());
            }
            &doc["edits"]
        }
        _ => return Err(invalid()),
    };
    let edits = entries
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(parse_text_edit_value)
        .collect::<Option<Vec<_>>>()
        .ok_or_else(invalid)?;
    TextEdit::apply_all(text, &edits)
}

impl LspClient {
    pub(crate) fn implementations(
        &self,
        path: &Path,
        pos: TextPosition,
    ) -> CoreResult<Option<Vec<LocationLink>>> {
        if !self.vision.implementation {
            return Ok(None);
        }
        let response = self.request(
            "textDocument/implementation",
            at(path, pos),
            Duration::from_millis(1200),
        )?;
        Ok(Some(parse_locations_response(&response)))
    }

    pub(crate) fn highlights(
        &self,
        path: &Path,
        pos: TextPosition,
        cancel: &AtomicBool,
    ) -> CoreResult<Option<Vec<DocumentHighlight>>> {
        if !self.vision.highlight || cancel.load(Ordering::Acquire) {
            return Ok(None);
        }
        let v = self.request_inner(
            "textDocument/documentHighlight",
            at(path, pos),
            Duration::from_millis(750),
            Some(cancel),
        )?;
        Ok(Some(highlights(&v)).filter(|v| !v.is_empty()))
    }

    pub(crate) fn linked(
        &self,
        path: &Path,
        text: &str,
        pos: TextPosition,
        cancel: &AtomicBool,
    ) -> CoreResult<Option<LinkedEditingRanges>> {
        if !self.vision.linked || cancel.load(Ordering::Acquire) {
            return Ok(None);
        }
        let v = self.request_inner(
            "textDocument/linkedEditingRange",
            at(path, pos),
            Duration::from_millis(750),
            Some(cancel),
        )?;
        Ok(linked(text, &v))
    }

    pub(crate) fn lenses(&self, path: &Path) -> CoreResult<Option<Vec<CodeLens>>> {
        if !self.vision.lenses {
            return Ok(None);
        }
        let v = self.request(
            "textDocument/codeLens",
            json!({"textDocument":{"uri":path_to_uri(path)}}),
            Duration::from_millis(1200),
        )?;
        let deadline = std::time::Instant::now() + Duration::from_millis(1200);
        let mut result = vec![];
        for item in v.as_array().into_iter().flatten() {
            if let Some(ready) = lens(item) {
                result.push(ready)
            } else if self.vision.resolve
                && item["command"].is_null()
                && std::time::Instant::now() < deadline
            {
                match self.request(
                    "codeLens/resolve",
                    item.clone(),
                    deadline.saturating_duration_since(std::time::Instant::now()),
                ) {
                    Ok(resolved) => result.extend(lens(&resolved)),
                    Err(err) => {
                        log::debug!("codeLens/resolve: {err}");
                        break;
                    }
                }
            }
        }
        Ok(Some(result).filter(|v| !v.is_empty()))
    }

    pub(crate) fn organize(&self, path: &Path, text: &str) -> CoreResult<Option<String>> {
        if !self.vision.organize {
            return Ok(None);
        }
        let timeout = Duration::from_millis(1200);
        let revision = || {
            self.published_diagnostics
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&protocol::absolute(path))
                .map(|d| d.version)
        };
        let version = revision();
        let actions = self.request(
            "textDocument/codeAction",
            import_params(path, text),
            timeout,
        )?;
        for action in actions.as_array().into_iter().flatten() {
            if action["kind"] != ORGANIZE || !action["disabled"].is_null() {
                continue;
            }
            let resolved;
            let action = if action["edit"].is_null()
                && self.vision.resolve_action
                && !action["data"].is_null()
            {
                resolved = self.request("codeAction/resolve", action.clone(), timeout)?;
                &resolved
            } else {
                action
            };
            if !action["disabled"].is_null() {
                continue;
            }
            if revision() != version {
                return Err(CoreError::InvalidInput(
                    "Document changed during Organize Imports".into(),
                ));
            }
            if let Some(edit) = action.get("edit") {
                return imports(path, text, version, edit).map(Some);
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protocol_actions_and_utf16() {
        let path = std::env::current_dir().unwrap().join("Index.ets");
        let params = import_params(&path, "a\n🔍");
        assert_eq!(params["context"]["only"], json!([ORGANIZE]));
        assert_eq!(params["range"]["end"]["character"], 2);
        assert_eq!(
            at(&path, TextPosition { line: 3, column: 4 })["position"],
            json!({"line":3,"character":4})
        );
        let range = json!({"start":{"line":0,"character":0},"end":{"line":0,"character":1}});
        let h =
            highlights(&json!([{"range":range,"kind":2},{"range":range,"kind":3},{"range":range}]));
        assert_eq!(
            h.iter().map(|h| h.kind).collect::<Vec<_>>(),
            [
                HighlightKind::Read,
                HighlightKind::Write,
                HighlightKind::Text
            ]
        );
        let ready = json!({"range":range,"command":{"title":"3 references","command":"unknown"}});
        assert_eq!(lens(&ready).unwrap().action, LensAction::References(3));
        let v = json!({"ranges":[range,{"start":{"line":0,"character":2},"end":{"line":0,"character":3}}],"wordPattern":"[a-z]+"});
        assert_eq!(
            linked("a a", &v).unwrap().word_pattern.as_deref(),
            Some("[a-z]+")
        );
        assert!(linked("a b", &v).is_none());
        let edit = json!({"range":range,"newText":"A"});
        let stale = json!({"documentChanges":[{"textDocument":{"uri":path_to_uri(&path),"version":5},"edits":[edit]}]});
        assert!(imports(&path, "ab", Some(6), &stale).is_err());
        assert_eq!(
            imports(
                &path,
                "ab",
                None,
                &json!({"changes":{(path_to_uri(&path)):[edit]}})
            )
            .unwrap(),
            "Ab"
        );
        assert!(
            imports(
                &path,
                "ab",
                None,
                &json!({"changes":{(path_to_uri(&path)):[edit],"file:///other.ts":[]}})
            )
            .is_err()
        );
        assert!(
            imports(
                &path,
                "ab",
                None,
                &json!({"documentChanges":[{"kind":"delete","uri":path_to_uri(&path)}]})
            )
            .is_err()
        );
    }
}
