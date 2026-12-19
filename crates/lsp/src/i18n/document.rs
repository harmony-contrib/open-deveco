use std::{collections::BTreeMap, ops::Range, path::Path};

use open_deveco_core::{CoreError, CoreResult, TextEdit, TextPosition, TextRange};
use serde_json::Value;

use super::{Key, language::locale};
use crate::json5_validator::locate::{Segment, position_at, scan_objects};

/// A module's root can contain many element files for one language and kind.
pub(crate) fn resource(path: &Path) -> Option<(&Path, &str)> {
    if !matches!(path.extension()?.to_str()?, "json" | "json5") {
        return None;
    }
    let element = path.parent()?;
    let directory = element.parent()?;
    let root = directory.parent()?;
    let qualifier = directory.file_name()?.to_str()?;
    (element.ends_with("element")
        && root.ends_with("resources")
        && (qualifier == "base" || locale(qualifier).is_some()))
    .then_some((root, qualifier))
}

#[derive(Default)]
struct Spans {
    name: Range<usize>,
    value: Range<usize>,
    members: BTreeMap<usize, Range<usize>>,
}

pub(super) struct Document {
    pub text: String,
    pub data: Value,
    pub rows: BTreeMap<Key, usize>,
    lines: Vec<usize>,
    headers: BTreeMap<String, Range<usize>>,
    locations: BTreeMap<Key, Spans>,
}

#[derive(Clone, Copy)]
pub(super) enum Anchor {
    Header,
    Name,
    Value,
    Member(usize),
}

const KINDS: [&str; 3] = ["string", "plural", "strarray"];

// Never infer deletions from an incomplete array, even if the JSON itself is valid.
fn valid(data: &Value) -> bool {
    data.is_object()
        && KINDS.into_iter().all(|kind| {
            let mut names = std::collections::BTreeSet::new();
            data.get(kind).is_none_or(|items| {
                items.as_array().is_some_and(|rows| {
                    rows.iter().all(|row| {
                        row["name"]
                            .as_str()
                            .is_some_and(|name| !name.is_empty() && names.insert(name))
                            && if kind == "string" {
                                row["value"].is_string()
                            } else {
                                row["value"].is_array()
                            }
                    })
                })
            })
        })
}

impl Document {
    pub fn read(text: String) -> Self {
        let data = json5::from_str::<Value>(&text)
            .ok()
            .filter(valid)
            .unwrap_or(Value::Null);
        let mut rows = BTreeMap::new();
        let mut headers = BTreeMap::new();
        let mut locations = BTreeMap::new();
        let lines = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        for loc in scan_objects(&text) {
            let [Segment::Key(kind), tail @ ..] = loc.path.as_slice() else {
                continue;
            };
            if !KINDS.contains(&kind.as_str()) {
                continue;
            }
            if tail.is_empty()
                && let Some(span) = loc.key
            {
                headers.insert(kind.clone(), span);
                continue;
            }
            let [Segment::Index(i), Segment::Key(field), rest @ ..] = tail else {
                continue;
            };
            let Some(name) = data[kind][*i]["name"].as_str() else {
                continue;
            };
            let key = Key {
                kind: kind.clone(),
                name: name.into(),
            };
            rows.insert(key.clone(), *i);
            let spans = locations.entry(key).or_insert_with(Spans::default);
            match (field.as_str(), rest) {
                ("name", []) => spans.name = loc.value,
                ("value", []) => spans.value = loc.value,
                ("value", [Segment::Index(i)]) => {
                    spans.members.entry(*i).or_insert(loc.value);
                }
                ("value", [Segment::Index(i), Segment::Key(field)]) if field == "value" => {
                    spans.members.insert(*i, loc.value);
                }
                _ => {}
            }
        }
        Self {
            text,
            data,
            rows,
            lines,
            headers,
            locations,
        }
    }

    pub fn has_kind(&self, kind: &str) -> bool {
        self.data[kind].is_array()
    }

    pub fn row(&self, key: &Key) -> Option<&Value> {
        Some(&self.data[&key.kind][*self.rows.get(key)?])
    }

    pub fn location(&self, key: &Key, anchor: Anchor) -> TextRange {
        let span = match (anchor, self.locations.get(key)) {
            (Anchor::Name, Some(s)) => Some(&s.name),
            (Anchor::Value, Some(s)) => Some(&s.value),
            (Anchor::Member(i), Some(s)) => s.members.get(&i),
            _ => self.headers.get(&key.kind),
        }
        .cloned()
        .unwrap_or_else(|| {
            let start = self.text.find('{').unwrap_or(0);
            start..(start + 1).min(self.text.len())
        });
        let position = |offset| {
            let line = self.lines.partition_point(|&i| i <= offset) - 1;
            TextPosition {
                line: line as u32,
                column: self.text[self.lines[line]..offset].encode_utf16().count() as u32,
            }
        };
        TextRange {
            start: position(span.start),
            end: position(span.end),
        }
    }

    pub fn edit(&self, updated: &Value) -> CoreResult<TextEdit> {
        let mut new_text = open_deveco_json5_edit::patch(&self.text, &self.data, updated)
            .map_err(|err| CoreError::InvalidInput(err.into()))?;
        if serde_json::from_str::<Value>(&self.text).is_ok()
            && serde_json::from_str::<Value>(&new_text).is_err()
        {
            // Removing the last item may leave a JSON5 trailing comma.
            new_text = serde_json::to_string_pretty(updated)
                .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
            if self.text.ends_with('\n') {
                new_text.push('\n');
            }
        }
        Ok(TextEdit {
            range: TextRange {
                start: TextPosition::default(),
                end: position_at(&self.text, self.text.len()),
            },
            new_text,
        })
    }
}
