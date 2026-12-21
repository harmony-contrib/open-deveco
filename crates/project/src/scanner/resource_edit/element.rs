use super::{CoreResult, ResourceEdit, Value, invalid, json};
use std::{collections::BTreeSet, sync::LazyLock};

/// Qualifier groups have a fixed priority. A group may occur at most once.
pub(crate) fn valid_qualifier(name: &str) -> bool {
    if name == "base" {
        return true;
    }
    static LOCALE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^[a-z]{2,3}(?:_[A-Z][a-z]{3})?(?:_[A-Z]{2}|_[0-9]{3})?$").unwrap()
    });
    static MOBILE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^mcc[0-9]{3}(?:_mnc[0-9]{2,3})?$").unwrap());
    let mut previous = 0;
    for part in name.split('-') {
        let group = match part {
            "vertical" | "horizontal" => 3,
            "phone" | "tablet" | "tv" | "car" | "wearable" | "liteWearable" | "smartVision"
            | "2in1" | "pc" => 4,
            "light" | "dark" => 5,
            "sdpi" | "mdpi" | "ldpi" | "xldpi" | "xxldpi" | "xxxldpi" => 6,
            _ if MOBILE.is_match(part) => 1,
            _ if LOCALE.is_match(part) => 2,
            _ => return false,
        };
        if group <= previous {
            return false;
        }
        previous = group;
    }
    true
}

pub(super) fn display(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

fn integer(v: &Value) -> bool {
    v.as_i64().is_some_and(|i| i32::try_from(i).is_ok())
        || v.as_str()
            .is_some_and(|s| s.starts_with("$integer:") || s.parse::<i32>().is_ok())
}

pub(super) fn parse(edit: &ResourceEdit) -> CoreResult<Value> {
    let kind = edit.kind.as_str();
    let raw = edit.value.trim();
    if kind == "string" {
        return Ok(json!(edit.value));
    }
    if raw.is_empty() {
        return Err(invalid("Resource value is empty"));
    }
    if matches!(kind, "color" | "float")
        || raw
            .strip_prefix('$')
            .is_some_and(|s| s.starts_with(&format!("{kind}:")))
    {
        return Ok(json!(raw));
    }
    if kind == "symbol" && !raw.starts_with(['{', '[', '"', '\'']) && raw.parse::<u32>().is_err() {
        return Ok(json!(raw));
    }
    let value: Value = json5::from_str(raw).map_err(invalid)?;
    let valid = match kind {
        "boolean" => value.is_boolean(),
        "integer" => integer(&value),
        "symbol" => value.is_string() || value.as_u64().is_some_and(|n| u32::try_from(n).is_ok()),
        "intarray" => value.as_array().is_some_and(|a| a.iter().all(integer)),
        "strarray" => value
            .as_array()
            .is_some_and(|a| a.iter().all(Value::is_string)),
        "plural" => value.as_array().is_some_and(|items| {
            let mut keys = BTreeSet::new();
            items.iter().all(|item| {
                item["value"].is_string()
                    && item["quantity"].as_str().is_some_and(|key| {
                        matches!(key, "zero" | "one" | "two" | "few" | "many" | "other")
                            && keys.insert(key)
                    })
            }) && keys.contains("other")
        }),
        "pattern" => value.as_array().is_some_and(|a| {
            a.iter()
                .all(|item| item["name"].is_string() && item.get("value").is_some())
        }),
        _ => false,
    };
    if !valid {
        return Err(invalid(format!("Invalid {kind} value")));
    }
    Ok(value)
}
