//! Completion resolve data stays on the connection that produced it. Every
//! lookup is also bound to one didOpen/didChange, even after a close/reopen.
use super::*;
use std::{borrow::Cow, collections::VecDeque};

const MAX_ITEMS: usize = 8192;
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
pub(super) struct Cache {
    batches: VecDeque<Batch>,
    len: usize,
}

struct Batch {
    stamp: u64,
    first: u64,
    items: Vec<Value>,
    data: Option<Value>,
    expected_labels: HashMap<u64, String>,
}

impl Cache {
    fn publish(
        &mut self,
        stamp: u64,
        raw: Vec<Value>,
        data: Option<&Value>,
        result: &mut [CompletionItem],
    ) {
        if raw.is_empty() {
            return;
        }
        while self.batches.len() >= 8 || self.len + raw.len() > 2 * MAX_ITEMS {
            let Some(expired) = self.batches.pop_front() else {
                break;
            };
            self.len -= expired.items.len();
        }
        let first = NEXT_ID.fetch_add(raw.len() as u64, Ordering::Relaxed);
        for item in result {
            if let Some(index) = &mut item.resolve_id {
                *index += first;
            }
        }
        self.len += raw.len();
        self.batches.push_back(Batch {
            stamp,
            first,
            items: raw,
            data: data.cloned(),
            expected_labels: HashMap::new(),
        });
    }

    fn set_expected_label(&mut self, stamp: u64, id: u64, display_label: String) {
        if let Some(batch) = self
            .batches
            .iter_mut()
            .filter(|b| b.stamp == stamp)
            .find(|b| id >= b.first && ((id - b.first) as usize) < b.items.len())
        {
            batch.expected_labels.insert(id, display_label);
        }
    }

    fn get_for_label(&self, stamp: u64, id: u64, item_label: &str) -> Option<(Value, bool)> {
        self.batches
            .iter()
            .filter(|b| b.stamp == stamp)
            .find_map(|b| {
                let index = usize::try_from(id.checked_sub(b.first)?).ok()?;
                let mut item = b.items.get(index)?.clone();
                if item.get("data").is_none()
                    && let Some(data) = &b.data
                {
                    item["data"] = data.clone();
                }
                let expected = b
                    .expected_labels
                    .get(&id)
                    .map(String::as_str)
                    .or_else(|| item["label"].as_str());
                let matches = expected == Some(item_label);
                Some((item, matches))
            })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn get(&self, stamp: u64, id: u64) -> Option<Value> {
        self.batches
            .iter()
            .filter(|b| b.stamp == stamp)
            .find_map(|b| {
                let index = usize::try_from(id.checked_sub(b.first)?).ok()?;
                let mut item = b.items.get(index)?.clone();
                if item.get("data").is_none()
                    && let Some(data) = &b.data
                {
                    item["data"] = data.clone();
                }
                Some(item)
            })
    }
    pub(super) fn expire(&mut self, stamp: u64) {
        self.batches.retain(|batch| {
            if batch.stamp == stamp {
                self.len -= batch.items.len();
                false
            } else {
                true
            }
        });
    }
}

pub(super) fn capabilities() -> Value {
    json!({
        "completionItem":{
            "snippetSupport":true,
            "insertReplaceSupport":true,
            "resolveSupport":{"properties":["additionalTextEdits","documentation","detail"]}
        },
        "completionList":{"itemDefaults":["editRange","data","insertTextFormat"]}
    })
}

fn with_defaults<'a>(mut item: Cow<'a, Value>, defaults: &Value) -> Option<Cow<'a, Value>> {
    let label = item.get("label")?.as_str()?;
    if item.get("textEdit").is_none()
        && let Some(range) = defaults.get("editRange")
    {
        let text = item
            .get("textEditText")
            .or_else(|| item.get("insertText"))
            .and_then(Value::as_str)
            .unwrap_or(label);
        let mut edit = if range.get("insert").is_some() || range.get("replace").is_some() {
            range.clone()
        } else {
            json!({"range":range})
        };
        edit["newText"] = json!(text);
        item.to_mut()["textEdit"] = edit;
    }
    if item.get("insertTextFormat").is_none()
        && let Some(format) = defaults.get("insertTextFormat")
    {
        item.to_mut()["insertTextFormat"] = format.clone();
    }
    Some(item)
}

fn decode(item: &Value) -> Option<CompletionItem> {
    let label = item.get("label")?.as_str()?.to_owned();
    let kind = match item["kind"].as_u64().unwrap_or(1) {
        _ if item["insertTextFormat"].as_u64() == Some(2) => CompletionKind::Snippet,
        2 => CompletionKind::Method,
        3 => CompletionKind::Function,
        5 | 10 => CompletionKind::Property,
        6 => CompletionKind::Variable,
        7 => CompletionKind::Class,
        8 => CompletionKind::Interface,
        14 => CompletionKind::Keyword,
        15 => CompletionKind::Snippet,
        22 => CompletionKind::Struct,
        _ => CompletionKind::Text,
    };
    let detail = item["detail"]
        .as_str()
        .or_else(|| {
            item.pointer("/labelDetails/description")
                .and_then(Value::as_str)
        })
        .map(str::to_owned);
    let (range, insert_text) = if let Some(edit) = item.get("textEdit").filter(|v| !v.is_null()) {
        let range = edit
            .get("range")
            .or_else(|| edit.get("replace"))
            .or_else(|| edit.get("insert"))?;
        (
            Some(parse_range_value(range)?),
            Some(edit["newText"].as_str()?.to_owned()),
        )
    } else {
        (
            None,
            item["textEditText"]
                .as_str()
                .or_else(|| item["insertText"].as_str())
                .map(str::to_owned),
        )
    };
    // Never silently drop one member of an import transaction.
    let additional_text_edits = match &item["additionalTextEdits"] {
        Value::Null => Vec::new(),
        Value::Array(edits) => edits
            .iter()
            .map(parse_text_edit_value)
            .collect::<Option<_>>()?,
        _ => return None,
    };
    Some(CompletionItem {
        label,
        kind,
        detail,
        range,
        insert_text,
        additional_text_edits,
        resolve_id: None,
        documentation: item.get("documentation").and_then(markup_text),
        filter_text: item["filterText"].as_str().map(str::to_owned),
        sort_text: item["sortText"].as_str().map(str::to_owned),
    })
}

pub(crate) fn parse_with_raw(response: &Value) -> Vec<(CompletionItem, Value)> {
    let Some(items) = response
        .get("items")
        .and_then(Value::as_array)
        .or_else(|| response.as_array())
    else {
        return Vec::new();
    };
    let defaults = &response["itemDefaults"];
    items
        .iter()
        .filter_map(|raw| {
            let item = with_defaults(Cow::Borrowed(raw), defaults)?;
            let parsed = decode(&item)?;
            Some((parsed, item.into_owned()))
        })
        .collect()
}

#[cfg(test)]
pub(super) fn parse(response: &Value) -> Vec<CompletionItem> {
    let Some(items) = response
        .get("items")
        .and_then(Value::as_array)
        .or_else(|| response.as_array())
    else {
        return Vec::new();
    };
    decode_items(
        items.iter().map(Cow::Borrowed),
        &response["itemDefaults"],
        None,
    )
}

// A native result can contain thousands of rich candidates. Move the raw
// JSON items into the resolve cache, retaining the shared defaults once.
#[cfg_attr(not(test), allow(dead_code))]
fn parse_native(mut response: Value, cache: Option<(&Mutex<Cache>, u64)>) -> Vec<CompletionItem> {
    let defaults = response
        .get_mut("itemDefaults")
        .map(Value::take)
        .unwrap_or_default();
    let items = match response {
        Value::Array(items) => items,
        Value::Object(mut object) => match object.remove("items") {
            Some(Value::Array(items)) => items,
            _ => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    decode_items(items.into_iter().map(Cow::Owned), &defaults, cache)
}

fn plugin_completion_kind(kind: Option<i64>) -> open_deveco_core::PluginLspCompletionKind {
    use open_deveco_core::PluginLspCompletionKind as K;
    match kind {
        Some(1) => K::Text,
        Some(2) => K::Method,
        Some(3) => K::Function,
        Some(4) => K::Constructor,
        Some(5) => K::Field,
        Some(6) => K::Variable,
        Some(7) => K::Class,
        Some(8) => K::Interface,
        Some(9) => K::Module,
        Some(10) => K::Property,
        Some(11) => K::Unit,
        Some(12) => K::Value,
        Some(13) => K::Enum,
        Some(14) => K::Keyword,
        Some(15) => K::Snippet,
        Some(16) => K::Color,
        Some(17) => K::File,
        Some(18) => K::Reference,
        Some(19) => K::Folder,
        Some(20) => K::EnumMember,
        Some(21) => K::Constant,
        Some(22) => K::Struct,
        Some(23) => K::Event,
        Some(24) => K::Operator,
        Some(25) => K::TypeParameter,
        Some(other) => K::Other(i32::try_from(other).unwrap_or(1)),
        None => K::Text,
    }
}

fn plugin_completion_meta(item: &Value) -> Option<open_deveco_core::PluginLspCompletion> {
    let label = item.get("label")?.as_str()?.to_owned();
    let label_details = item.get("labelDetails").and_then(|details| {
        let detail = details
            .get("detail")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let description = details
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_owned);
        (detail.is_some() || description.is_some()).then_some(
            open_deveco_core::PluginLspCompletionLabelDetails {
                detail,
                description,
            },
        )
    });
    let detail = item
        .get("detail")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let kind = item
        .get("kind")
        .and_then(Value::as_i64)
        .map(|k| plugin_completion_kind(Some(k)));
    let insert_text_format = item
        .get("insertTextFormat")
        .and_then(Value::as_i64)
        .map(|fmt| match fmt {
            1 => open_deveco_core::PluginLspInsertTextFormat::PlainText,
            2 => open_deveco_core::PluginLspInsertTextFormat::Snippet,
            other => open_deveco_core::PluginLspInsertTextFormat::Other(
                i32::try_from(other).unwrap_or(1),
            ),
        });
    Some(open_deveco_core::PluginLspCompletion {
        label,
        label_details,
        detail,
        kind,
        insert_text_format,
    })
}

fn decode_items<'a>(
    items: impl Iterator<Item = Cow<'a, Value>>,
    defaults: &Value,
    cache: Option<(&Mutex<Cache>, u64)>,
) -> Vec<CompletionItem> {
    decode_items_with_meta(items, defaults, cache)
        .into_iter()
        .map(|(item, _)| item)
        .collect()
}

fn decode_items_with_meta<'a>(
    items: impl Iterator<Item = Cow<'a, Value>>,
    defaults: &Value,
    cache: Option<(&Mutex<Cache>, u64)>,
) -> Vec<(
    CompletionItem,
    Option<open_deveco_core::PluginLspCompletion>,
)> {
    let mut output = Vec::new();
    let mut raw = Vec::new();
    for item in items.take(MAX_ITEMS) {
        let Some(value) = with_defaults(item, defaults) else {
            continue;
        };
        let Some(mut decoded) = decode(&value) else {
            continue;
        };
        let meta = plugin_completion_meta(&value);
        if cache.is_some() && decoded.additional_text_edits.is_empty() {
            decoded.resolve_id = Some(raw.len() as u64);
            raw.push(value.into_owned());
        }
        output.push((decoded, meta));
    }
    if let Some((cache, stamp)) = cache {
        let mut decoded_only: Vec<CompletionItem> = output.iter().map(|(i, _)| i.clone()).collect();
        cache.lock().unwrap_or_else(|e| e.into_inner()).publish(
            stamp,
            raw,
            defaults.get("data"),
            &mut decoded_only,
        );
        for ((item, _), updated) in output.iter_mut().zip(decoded_only) {
            item.resolve_id = updated.resolve_id;
        }
    }
    output
}

fn parse_native_with_meta(
    mut response: Value,
    cache: Option<(&Mutex<Cache>, u64)>,
) -> Vec<(
    CompletionItem,
    Option<open_deveco_core::PluginLspCompletion>,
)> {
    let defaults = response
        .get_mut("itemDefaults")
        .map(Value::take)
        .unwrap_or_default();
    let items = match response {
        Value::Array(items) => items,
        Value::Object(mut object) => match object.remove("items") {
            Some(Value::Array(items)) => items,
            _ => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    decode_items_with_meta(items.into_iter().map(Cow::Owned), &defaults, cache)
}

pub(crate) fn resolved(mut initial: Value, response: Value) -> CoreResult<CompletionItem> {
    let error = || CoreError::InvalidInput("Invalid completion resolve response".into());
    let Value::Object(fields) = response else {
        return Err(error());
    };
    if fields
        .get("label")
        .is_some_and(|label| *label != initial["label"])
    {
        return Err(error());
    }
    for (key, value) in fields {
        // The original edit/filter/rank are part of the chosen candidate.
        // A resolve reply may only enrich fields advertised at initialize.
        if matches!(
            key.as_str(),
            "additionalTextEdits" | "documentation" | "detail"
        ) {
            initial[key] = value;
        }
    }
    decode(&initial).ok_or_else(error)
}

impl LspClient {
    pub fn complete(&self, path: &Path, pos: TextPosition) -> CoreResult<Vec<CompletionItem>> {
        Ok(self
            .complete_with_meta(path, pos)?
            .into_iter()
            .map(|(item, _)| item)
            .collect())
    }

    pub(crate) fn complete_with_meta(
        &self,
        path: &Path,
        pos: TextPosition,
    ) -> CoreResult<
        Vec<(
            CompletionItem,
            Option<open_deveco_core::PluginLspCompletion>,
        )>,
    > {
        let stamp = self.stamp(path);
        let response = self.request(
            "textDocument/completion",
            json!({
                "textDocument":{"uri":path_to_uri(path)},
                "position":{"line":pos.line,"character":pos.column}
            }),
            Duration::from_millis(800),
        )?;
        self.require_stamp(path, stamp)?;
        let cache = stamp
            .filter(|_| self.resolve_completion_supported)
            .map(|stamp| (&self.completions, stamp));
        let items = parse_native_with_meta(response, cache);
        self.require_stamp(path, stamp)?;
        Ok(items)
    }

    pub(crate) fn update_labeled_resolve(
        &self,
        path: &Path,
        resolve_id: u64,
        display_label: String,
    ) {
        if let Some(stamp) = self.stamp(path) {
            self.completions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .set_expected_label(stamp, resolve_id, display_label);
        }
    }

    /// Enrich a selection against the current version of this document.
    /// Eager items (including ones with immediate imports) need no request.
    pub fn resolve_completion(
        &self,
        path: &Path,
        item: &CompletionItem,
    ) -> CoreResult<CompletionItem> {
        if item.resolve_id.is_none() {
            return Ok(item.clone());
        }
        self.resolve_candidate(path, item)?
            .ok_or_else(|| CoreError::InvalidInput("Completion expired".into()))
    }

    /// Only a live owner may resolve the opaque ID. The manager can therefore
    /// probe active providers without leaking one server's data to another.
    pub(crate) fn resolve_candidate(
        &self,
        path: &Path,
        item: &CompletionItem,
    ) -> CoreResult<Option<CompletionItem>> {
        let (Some(id), Some(stamp)) = (item.resolve_id, self.stamp(path)) else {
            return Ok(None);
        };
        let Some((raw, label_matches)) = self
            .completions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_for_label(stamp, id, &item.label)
        else {
            return Ok(None);
        };
        if !label_matches {
            return Err(CoreError::InvalidInput(
                "Completion candidate changed".into(),
            ));
        }
        let response = self.request(
            "completionItem/resolve",
            raw.clone(),
            Duration::from_millis(1200),
        )?;
        self.require_stamp(path, Some(stamp))?;
        resolved(raw, response).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn range(a: u32, b: u32) -> Value {
        json!({"start":{"line":1,"character":a},"end":{"line":1,"character":b}})
    }
    #[test]
    fn server_snippet_format_takes_precedence_over_symbol_kind() {
        let input = json!({
            "itemDefaults":{"insertTextFormat":2},
            "items":[
                {"label":"Fetch","kind":2,"insertText":"fetch(${1:url})$0"},
                {"label":"Plain","kind":3,"insertTextFormat":1},
                {"label":"Server","kind":3,"insertTextFormat":2,"insertText":"literal"}
            ]
        });
        let values = parse(&input);
        assert_eq!(values[0].kind, CompletionKind::Snippet);
        assert_eq!(values[0].insert_text.as_deref(), Some("fetch(${1:url})$0"));
        assert_eq!(values[1].kind, CompletionKind::Function);
        assert_eq!(values[2].kind, CompletionKind::Snippet);
    }

    #[test]
    fn handles_are_local_and_bounded() {
        let cache = Mutex::new(Cache::default());
        let item =
            || parse_native(json!([{"label":"key","data":"private"}]), Some((&cache, 3))).remove(0);
        let first = item();
        let mut persisted = serde_json::to_value(&first).unwrap();
        assert!(persisted.get("resolve_id").is_none());
        assert!(persisted.get("data").is_none());
        assert!(persisted.get("additional_text_edits").is_none());
        persisted["resolve_id"] = json!(first.resolve_id);
        let restored: CompletionItem = serde_json::from_value(persisted).unwrap();
        assert!(restored.resolve_id.is_none());
        assert!(restored.additional_text_edits.is_empty());
        for _ in 0..8 {
            item();
        }
        let cache = cache.lock().unwrap();
        assert_eq!(cache.len, 8);
        assert!(cache.get(3, first.resolve_id.unwrap()).is_none());
    }

    #[test]
    fn materializes_defaults_and_preserves_the_exact_chosen_item() {
        let cache = Mutex::new(Cache::default());
        let input = json!({
        "itemDefaults":{"editRange":{"insert":range(2,3),"replace":range(2,5)},"data":{"id":99}},
        "items":[
            {"label":"Fetch","textEditText":"fetch()","sortText":"01"},
            {"label":"Fetch","data":[1,"opaque"]},
            {"label":"Ready","additionalTextEdits":[{"range":range(0,0),"newText":"import X"}]},
            {"label":"Invalid","additionalTextEdits":[{"newText":"partial"}]}
        ]});
        let values = parse_native(input, Some((&cache, 5)));
        assert_eq!(values.len(), 3);
        assert_eq!(values[0].range, parse_range_value(&range(2, 5)));
        assert_eq!(values[0].insert_text.as_deref(), Some("fetch()"));
        assert_eq!(values[2].additional_text_edits[0].new_text, "import X");
        assert!(values[2].resolve_id.is_none());
        let mut cache = cache.lock().unwrap();
        let key = values[0].resolve_id.unwrap();
        let raw = cache.get(5, key).unwrap();
        assert_eq!(raw["data"], json!({"id":99}));
        assert_eq!(
            cache.get(5, values[1].resolve_id.unwrap()).unwrap()["data"],
            json!([1, "opaque"])
        );
        assert!(cache.get(6, key).is_none());
        assert!(resolved(raw.clone(), json!({"label":"Changed"})).is_err());
        let complete=resolved(raw,json!({"documentation":{"value":"doc"},"additionalTextEdits":[{"range":range(0,0),"newText":"use lib;"}]})).unwrap();
        assert_eq!(complete.additional_text_edits[0].new_text, "use lib;");
        assert_eq!(complete.documentation.as_deref(), Some("doc"));
        assert_eq!(complete.range, values[0].range);
        assert!(complete.resolve_id.is_none());
        cache.expire(5);
        assert!(cache.get(5, key).is_none());
        assert_eq!(cache.len, 0);
    }
}
