//! Keep diagnostics on the connection that published them. In particular,
//! converting through the display DTO would lose numeric codes and opaque
//! diagnostic.data used to construct a quick fix.
use super::*;
use std::time::Instant;

type Report = Arc<Vec<Value>>;

fn overlaps(diagnostic: &Value, selection: TextRange) -> bool {
    let Some(range) = parse_range_value(&diagnostic["range"]) else {
        return false;
    };
    let key = |p: TextPosition| (p.line, p.column);
    let (a, b) = (key(range.start), key(range.end));
    let (from, to) = (key(selection.start), key(selection.end));
    if a > b || from > to {
        return false;
    }
    // A caret immediately after a squiggle is still on that symbol.
    if from == to || a == b {
        a <= to && from <= b
    } else {
        a < to && from < b
    }
}

impl LspClient {
    pub(super) fn published(&self, path: &Path) -> Option<Report> {
        self.published_diagnostics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&protocol::absolute(path))?
            .published
            .clone()
    }

    pub fn diagnostics_for(&self, path: &Path) -> Vec<Diagnostic> {
        self.published(path)
            .map(|items| parse_diagnostics(&protocol::absolute(path), &items))
            .unwrap_or_default()
    }

    /// An empty successful report is authoritative. Absence allows local
    /// fallback. Pull and push reports use the same per-document lifetime.
    pub(crate) fn document_diagnostics(&self, path: &Path) -> Option<Vec<Diagnostic>> {
        let reports = self.report(path)?;
        Some(parse_diagnostics(path, &reports))
    }

    fn report(&self, path: &Path) -> Option<Report> {
        let canonical = protocol::absolute(path);
        let stamp = self.stamp(path)?;
        if self.pull_diagnostics {
            match self.request(
                "textDocument/diagnostic",
                json!({"textDocument":{"uri":path_to_uri(path)}}),
                Duration::from_secs(3),
            ) {
                Ok(mut response) => {
                    if let Some(Value::Array(items)) = response.get_mut("items").map(Value::take) {
                        let published = Arc::new(items);
                        let mut documents = self
                            .published_diagnostics
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        let current = documents
                            .get_mut(&canonical)
                            .filter(|doc| doc.stamp == stamp)?;
                        current.published = Some(published.clone());
                        self.diagnostic_publication.notify_all();
                        return Some(published);
                    }
                }
                Err(err) => log::debug!("LSP diagnostics failed: {err}"),
            }
        }
        let documents = self
            .published_diagnostics
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (documents, _) = self
            .diagnostic_publication
            .wait_timeout_while(documents, Duration::from_millis(250), |entries| {
                entries
                    .get(&canonical)
                    .is_some_and(|slot| slot.stamp == stamp && slot.published.is_none())
            })
            .unwrap_or_else(|e| e.into_inner());
        documents
            .get(&canonical)
            .filter(|slot| slot.stamp == stamp)?
            .published
            .clone()
    }

    pub fn code_actions(&self, path: &Path, range: TextRange) -> CoreResult<Vec<CodeAction>> {
        self.filtered_actions(path, range, None)
    }

    /// Preserve the original payload of accepted diagnostics, including opaque
    /// data. Filtering the display DTO alone would let disabled fixes reappear.
    pub(crate) fn filtered_actions(
        &self,
        path: &Path,
        range: TextRange,
        accept: Option<&dyn Fn(&Diagnostic) -> bool>,
    ) -> CoreResult<Vec<CodeAction>> {
        let accepted = |item: &Value| {
            accept.is_none_or(|f| {
                parse_diagnostics(path, std::slice::from_ref(item))
                    .first()
                    .is_some_and(f)
            })
        };
        let stamp = self.stamp(path);
        let report = self
            .published(path)
            .or_else(|| self.report(path))
            .unwrap_or_default();
        let mut diagnostics = report
            .iter()
            .filter(|d| overlaps(d, range))
            .collect::<Vec<_>>();
        self.require_stamp(path, stamp)?;
        if !diagnostics.is_empty() && accept.is_some() {
            diagnostics.retain(|d| accepted(d));
            if diagnostics.is_empty() {
                return Ok(Vec::new());
            }
        }
        let timeout = Duration::from_millis(1200);
        let response = self.request(
            "textDocument/codeAction",
            json!({
                "textDocument":{"uri":path_to_uri(path)},
                "range":range_to_json(range),
                "context":{"diagnostics":diagnostics,"triggerKind":1}
            }),
            timeout,
        )?;
        self.require_stamp(path, stamp)?;
        // Bound all deferred lookups together. Commands are never executed.
        let deadline = Instant::now() + timeout;
        let mut ready = Vec::new();
        let mut failure = None;
        if let Value::Array(items) = response {
            for mut item in items {
                if item["diagnostics"]
                    .as_array()
                    .is_some_and(|list| list.iter().any(|d| !accepted(d)))
                    || !item["disabled"].is_null()
                    || item["command"].is_string()
                    || !item["title"].is_string()
                {
                    continue;
                }
                if item["edit"].is_null() && self.vision.resolve_action {
                    self.require_stamp(path, stamp)?;
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        failure.get_or_insert_with(|| {
                            CoreError::ProcessFailed("codeAction/resolve timed out".into())
                        });
                        continue;
                    }
                    match self.request("codeAction/resolve", item.clone(), remaining) {
                        Ok(resolved)
                            if resolved["disabled"].is_null()
                                && (resolved["title"].is_null()
                                    || resolved["title"] == item["title"]) =>
                        {
                            item["edit"] = resolved["edit"].clone();
                        }
                        Ok(_) => continue,
                        Err(e) => {
                            log::warn!("LSP codeAction/resolve failed: {e}");
                            failure = Some(e);
                            continue;
                        }
                    }
                }
                if item["edit"].is_null() {
                    continue;
                }
                if let Err(error) = self.validate_action(&item["edit"]) {
                    log::warn!("Rejected a code action: {error}");
                    failure = Some(error);
                    continue;
                }
                ready.push(item);
            }
        }
        self.require_stamp(path, stamp)?;
        let output = parse_code_actions_response(&Value::Array(ready));
        if output.is_empty()
            && let Some(error) = failure
        {
            return Err(CoreError::InvalidInput(format!(
                "Cannot resolve code action: {error}"
            )));
        }
        Ok(output)
    }

    fn validate_action(&self, edit: &Value) -> CoreResult<()> {
        let invalid = || CoreError::InvalidInput("Invalid or stale code action edit".into());
        let valid = |uri: &str, items: &Value| {
            let file = open_deveco_core::path::file_uri_to_path(uri).ok_or_else(invalid)?;
            validate_edits(items)?;
            Ok::<_, CoreError>(file)
        };
        match (edit.get("changes"), edit.get("documentChanges")) {
            (Some(changes), None) => {
                for (uri, items) in changes.as_object().ok_or_else(invalid)? {
                    valid(uri, items)?;
                }
            }
            (None, Some(changes)) => {
                for doc in changes.as_array().ok_or_else(invalid)? {
                    let file = &doc["textDocument"];
                    let path = valid(file["uri"].as_str().ok_or_else(invalid)?, &doc["edits"])?;
                    if !file["version"].is_null() {
                        let version = file["version"].as_i64().ok_or_else(invalid)?;
                        if self
                            .published_diagnostics
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .get(&path)
                            .is_none_or(|document| document.version != version)
                        {
                            return Err(invalid());
                        }
                    }
                }
            }
            _ => return Err(invalid()),
        }
        Ok(())
    }
}

fn validate_edits(items: &Value) -> CoreResult<()> {
    let invalid = || CoreError::InvalidInput("Invalid code action text edit".into());
    let mut ranges = Vec::new();
    for item in items.as_array().ok_or_else(invalid)? {
        let range = parse_range_value(&item["range"]).ok_or_else(invalid)?;
        let start = (range.start.line, range.start.column);
        let end = (range.end.line, range.end.column);
        if start > end || !item["newText"].is_string() || item.get("annotationId").is_some() {
            return Err(invalid());
        }
        ranges.push((start, end));
    }
    ranges.sort_unstable();
    if ranges.windows(2).any(|r| r[0].1 > r[1].0) {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn span(line: u32, a: u32, b: u32) -> TextRange {
        TextRange {
            start: TextPosition { line, column: a },
            end: TextPosition { line, column: b },
        }
    }
    #[test]
    fn quick_fixes_follow_the_selection_and_its_caret() {
        let diagnostic = json!({"range":range_to_json(span(2,4,9))});
        assert!(overlaps(&diagnostic, span(2, 4, 4)));
        assert!(overlaps(&diagnostic, span(2, 9, 9)));
        assert!(overlaps(&diagnostic, span(2, 3, 6)));
        assert!(!overlaps(&diagnostic, span(2, 0, 4)));
        assert!(!overlaps(&diagnostic, span(2, 9, 12)));
        assert!(!overlaps(&diagnostic, span(1, 4, 9)));
        assert!(!overlaps(&json!({}), span(2, 4, 9)));
    }
    #[test]
    fn never_apply_a_subset_of_a_malformed_fix() {
        let edit = |a, b| json!({"range":range_to_json(span(0,a,b)),"newText":"ok"});
        assert!(validate_edits(&json!([edit(4, 6), edit(0, 4)])).is_ok());
        assert!(validate_edits(&json!([edit(0, 4), edit(3, 5)])).is_err());
        assert!(validate_edits(&json!([edit(0,4),{"range":false}])).is_err());
        assert!(validate_edits(&json!([edit(4, 2)])).is_err());
    }
}
