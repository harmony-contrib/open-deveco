use std::path::PathBuf;

use serde_json::{Value, json};

use super::{
    Key, Rule,
    document::Anchor,
    language::{Language, arguments},
};
use crate::oxc_engine::policy::Policy;

pub(super) struct Finding {
    pub file: PathBuf,
    pub rule: Rule,
    pub anchor: Anchor,
    pub detail: String,
    pub change: Option<Change>,
}

pub(super) enum Change {
    Insert(Value),
    Create(PathBuf, Value),
    Remove,
    Fill(Vec<Value>),
}

impl Change {
    pub fn apply(&self, data: &mut Value, key: &Key) {
        let rows = data[&key.kind].as_array_mut();
        match self {
            // Creating another file needs a separate, explicit Quick Fix.
            Self::Create(_, _) => {}
            Self::Insert(value) => {
                if let Some(rows) = rows {
                    rows.push(value.clone());
                } else {
                    data[&key.kind] = json!([value]);
                }
            }
            Self::Remove => {
                if let Some(rows) = rows {
                    rows.retain(|row| row["name"] != key.name);
                }
            }
            Self::Fill(values) => {
                if let Some(row) =
                    rows.and_then(|rows| rows.iter_mut().find(|row| row["name"] == key.name))
                    && let Some(items) = row["value"].as_array_mut()
                {
                    items.extend(values.iter().cloned());
                }
            }
        }
    }
}

fn mark(value: &mut Value) {
    match value {
        Value::String(s) => s.insert_str(0, "[TODO] "),
        Value::Array(entries) => entries.iter_mut().for_each(mark),
        Value::Object(map) => {
            if let Some(v) = map.get_mut("value") {
                mark(v)
            }
        }
        _ => {}
    }
}

fn variant<'a>(values: &'a [Value], category: &str) -> Option<&'a Value> {
    values.iter().find(|item| item["quantity"] == category)
}

fn fill(values: &[Value], base: &[Value], language: &Language) -> Vec<Value> {
    language
        .quantities
        .iter()
        .filter(|category| variant(values, category).is_none())
        .map(|category| {
            let mut value = variant(base, category)
                .or_else(|| variant(base, "other"))
                .or_else(|| variant(values, "other"))
                .and_then(|item| item.get("value"))
                .cloned()
                .unwrap_or_else(|| json!(""));
            mark(&mut value);
            json!({"quantity":category,"value":value})
        })
        .collect()
}

fn text(value: &Value) -> Option<&str> {
    value.get("value").unwrap_or(value).as_str()
}

pub(super) struct Comparison<'a> {
    pub file: &'a PathBuf,
    pub qualifier: &'a str,
    pub key: &'a Key,
    pub language: &'a Language,
    pub policy: &'a Policy,
}

impl Comparison<'_> {
    pub fn inspect(&self, base: Option<&Value>, target: Option<&Value>, out: &mut Vec<Finding>) {
        use Rule::*;
        let mut emit = |rule, anchor, extra: &str, change| {
            if self.policy.rule(rule).is_some() {
                out.push(Finding {
                    file: self.file.clone(),
                    rule,
                    anchor,
                    detail: format!(
                        "{} · {}.{}{}",
                        self.qualifier, self.key.kind, self.key.name, extra
                    ),
                    change,
                });
            }
        };
        let Some(base) = base else {
            if target.is_some() {
                emit(Redundant, Anchor::Name, "", Some(Change::Remove));
            }
            return;
        };
        if base["attr"]["translatable"] == false || base["translatable"] == false {
            return;
        }
        let Some(target) = target else {
            let mut row = base.clone();
            if self.key.kind == "string" {
                let comment = row["comment"].as_str().unwrap_or_default();
                row["comment"] = Value::String(format!("[TODO] {comment}").trim_end().to_owned());
            } else {
                mark(&mut row);
            }
            if self.key.kind == "plural"
                && let Some(values) = row["value"].as_array_mut()
            {
                values.extend(fill(
                    values,
                    base["value"].as_array().unwrap(),
                    self.language,
                ));
            }
            if let Some((root, "base")) = super::resource(self.file) {
                let path = root
                    .join(self.qualifier)
                    .join("element")
                    .join(format!("{}.json", self.key.kind));
                let data = json!({(&self.key.kind):[row]});
                emit(Missing, Anchor::Name, "", Some(Change::Create(path, data)));
            } else {
                emit(Missing, Anchor::Header, "", Some(Change::Insert(row)));
            }
            return;
        };
        let original = &base["value"];
        let translated = &target["value"];
        let placeholder = target["comment"]
            .as_str()
            .is_some_and(|s| s.starts_with("[TODO]"));
        let mut pairs = Vec::new();
        if let Some(items) = translated.as_array() {
            let base = original.as_array().map_or(&[][..], Vec::as_slice);
            let plural = self.key.kind == "plural";
            if plural {
                let missing = fill(items, base, self.language);
                if !missing.is_empty() {
                    let categories = missing
                        .iter()
                        .filter_map(|v| v["quantity"].as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    emit(
                        Quantity,
                        Anchor::Value,
                        &format!(" · {categories}"),
                        Some(Change::Fill(missing)),
                    );
                }
            } else if items.len() != base.len() {
                emit(
                    ArrayLength,
                    Anchor::Value,
                    &format!(" · {} / {}", items.len(), base.len()),
                    None,
                );
            }
            for (index, item) in items.iter().enumerate() {
                let source = if plural {
                    item["quantity"]
                        .as_str()
                        .and_then(|q| variant(base, q))
                        .or_else(|| variant(base, "other"))
                } else {
                    base.get(index)
                };
                pairs.push((Anchor::Member(index), source.and_then(text), text(item)));
            }
        } else {
            pairs.push((Anchor::Value, text(original), text(translated)));
        }
        for (anchor, source, target) in pairs {
            let Some(target) = target else { continue };
            if source.is_some_and(|s| arguments(s) != arguments(target)) {
                emit(FormatArgs, anchor, "", None);
            }
            if !placeholder
                && self.policy.rule(Hybrid).is_some()
                && !target.starts_with("[TODO] ")
                && self.language.hybrid(target, &self.policy.allowed_terms)
            {
                emit(Hybrid, anchor, "", None);
            }
        }
    }
}
