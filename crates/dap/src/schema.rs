//! Pure-Rust JSON Schema validation for plugin DAP `schema_path` launch and
//! attach configurations without extra external schema-crate dependencies.

use std::collections::BTreeSet;

use open_deveco_core::{CoreError, CoreResult};
use serde_json::Value;

const MAX_DEPTH: usize = 32;

/// Validate a DAP launch/attach `instance` against a parsed JSON Schema document.
pub(crate) fn validate(schema: &Value, instance: &Value) -> CoreResult<()> {
    let mut errors = Vec::new();
    let mut active_refs = BTreeSet::new();
    validate_node(
        schema,
        schema,
        instance,
        "$",
        0,
        &mut active_refs,
        &mut errors,
    );
    if errors.is_empty() {
        Ok(())
    } else {
        Err(CoreError::InvalidInput(format!(
            "Debug configuration does not match adapter schema: {}",
            errors.join("; ")
        )))
    }
}

fn resolve_pointer<'a>(root: &'a Value, pointer: &str) -> Option<&'a Value> {
    if pointer == "#" {
        return Some(root);
    }
    let rest = pointer.strip_prefix("#/")?;
    let mut current = root;
    for raw_seg in rest.split('/') {
        let decoded = raw_seg.replace("~1", "/").replace("~0", "~");
        match current {
            Value::Object(map) => current = map.get(&decoded)?,
            Value::Array(arr) => {
                let idx: usize = decoded.parse().ok()?;
                current = arr.get(idx)?;
            }
            _ => return None,
        }
    }
    Some(current)
}

fn matches_type(instance: &Value, kind: &str) -> bool {
    match kind {
        "object" => instance.is_object(),
        "array" => instance.is_array(),
        "string" => instance.is_string(),
        "boolean" => instance.is_boolean(),
        "null" => instance.is_null(),
        "number" => instance.is_number(),
        "integer" => {
            instance.is_i64()
                || instance.is_u64()
                || instance
                    .as_f64()
                    .is_some_and(|n| n.is_finite() && n.fract() == 0.0)
        }
        _ => true,
    }
}

fn as_f64(value: &Value) -> Option<f64> {
    if let Some(i) = value.as_i64() {
        Some(i as f64)
    } else if let Some(u) = value.as_u64() {
        Some(u as f64)
    } else {
        value.as_f64().filter(|n| n.is_finite())
    }
}

fn validate_node(
    root: &Value,
    schema: &Value,
    instance: &Value,
    path: &str,
    depth: usize,
    active_refs: &mut BTreeSet<String>,
    errors: &mut Vec<String>,
) {
    if depth > MAX_DEPTH {
        errors.push(format!("{path}: schema recursion depth limit exceeded"));
        return;
    }
    if errors.len() >= 16 {
        return;
    }
    match schema {
        Value::Bool(true) => return,
        Value::Bool(false) => {
            errors.push(format!("{path}: value is disallowed by schema"));
            return;
        }
        Value::Object(_) => {}
        _ => return,
    }
    let Some(obj) = schema.as_object() else {
        return;
    };

    if let Some(Value::String(reference)) = obj.get("$ref") {
        if let Some(target) = resolve_pointer(root, reference) {
            let key = format!("{path}@{reference}");
            if active_refs.insert(key.clone()) {
                validate_node(root, target, instance, path, depth + 1, active_refs, errors);
                active_refs.remove(&key);
            }
        } else {
            errors.push(format!("{path}: unresolved schema reference '{reference}'"));
        }
        // Draft-07 treats `$ref` as overriding sibling keywords, whereas Draft-2020-12
        // evaluates siblings too. If only `$ref` is present return early.
        if obj.len() == 1 {
            return;
        }
    }

    if let Some(expected_const) = obj.get("const")
        && instance != expected_const
    {
        errors.push(format!("{path}: expected constant {expected_const}"));
    }

    if let Some(Value::Array(variants)) = obj.get("enum")
        && !variants.iter().any(|v| v == instance)
    {
        errors.push(format!(
            "{path}: value must match one of the allowed enum values"
        ));
    }

    if let Some(ty) = obj.get("type") {
        let valid_type = match ty {
            Value::String(s) => matches_type(instance, s),
            Value::Array(arr) => arr
                .iter()
                .filter_map(Value::as_str)
                .any(|s| matches_type(instance, s)),
            _ => true,
        };
        if !valid_type {
            errors.push(format!("{path}: expected type {ty}"));
            return;
        }
    }

    if let Some(map) = instance.as_object() {
        if let Some(Value::Array(required)) = obj.get("required") {
            for req in required {
                if let Some(key) = req.as_str()
                    && !map.contains_key(key)
                {
                    errors.push(format!("{path}.{key}: missing required property"));
                }
            }
        }
        let props = obj.get("properties").and_then(Value::as_object);
        if let Some(props) = props {
            for (key, prop_schema) in props {
                if let Some(val) = map.get(key) {
                    let child_path = format!("{path}.{key}");
                    validate_node(
                        root,
                        prop_schema,
                        val,
                        &child_path,
                        depth + 1,
                        active_refs,
                        errors,
                    );
                }
            }
        }
        if let Some(additional) = obj.get("additionalProperties") {
            for (key, val) in map {
                if props.is_some_and(|p| p.contains_key(key)) {
                    continue;
                }
                match additional {
                    Value::Bool(false) => {
                        errors.push(format!("{path}.{key}: unknown property is not allowed"));
                    }
                    Value::Bool(true) => {}
                    sub => {
                        let child_path = format!("{path}.{key}");
                        validate_node(root, sub, val, &child_path, depth + 1, active_refs, errors);
                    }
                }
            }
        }
    }

    if let Some(items) = instance.as_array() {
        if let Some(min) = obj.get("minItems").and_then(Value::as_u64)
            && (items.len() as u64) < min
        {
            errors.push(format!("{path}: expected at least {min} items"));
        }
        if let Some(max) = obj.get("maxItems").and_then(Value::as_u64)
            && (items.len() as u64) > max
        {
            errors.push(format!("{path}: expected at most {max} items"));
        }
        if obj.get("uniqueItems").and_then(Value::as_bool) == Some(true) {
            for (i, left) in items.iter().enumerate() {
                if items[i + 1..].iter().any(|right| right == left) {
                    errors.push(format!("{path}: array items must be unique"));
                    break;
                }
            }
        }
        let mut prefix_len = 0;
        if let Some(Value::Array(prefix)) = obj.get("prefixItems") {
            prefix_len = prefix.len();
            for (idx, (sub, item)) in prefix.iter().zip(items.iter()).enumerate() {
                validate_node(
                    root,
                    sub,
                    item,
                    &format!("{path}[{idx}]"),
                    depth + 1,
                    active_refs,
                    errors,
                );
            }
        }
        match obj.get("items") {
            Some(Value::Array(tuple_schemas)) => {
                for (idx, (sub, item)) in tuple_schemas.iter().zip(items.iter()).enumerate() {
                    validate_node(
                        root,
                        sub,
                        item,
                        &format!("{path}[{idx}]"),
                        depth + 1,
                        active_refs,
                        errors,
                    );
                }
            }
            Some(item_schema) => {
                for (idx, item) in items.iter().enumerate().skip(prefix_len) {
                    validate_node(
                        root,
                        item_schema,
                        item,
                        &format!("{path}[{idx}]"),
                        depth + 1,
                        active_refs,
                        errors,
                    );
                }
            }
            None => {}
        }
    }

    if let Some(text) = instance.as_str() {
        let len = text.chars().count() as u64;
        if let Some(min) = obj.get("minLength").and_then(Value::as_u64)
            && len < min
        {
            errors.push(format!("{path}: string shorter than {min} characters"));
        }
        if let Some(max) = obj.get("maxLength").and_then(Value::as_u64)
            && len > max
        {
            errors.push(format!("{path}: string longer than {max} characters"));
        }
    }

    if let Some(num) = as_f64(instance) {
        if let Some(min) = obj.get("minimum").and_then(as_f64) {
            if obj.get("exclusiveMinimum").and_then(Value::as_bool) == Some(true) {
                if num <= min {
                    errors.push(format!("{path}: must be > {min}"));
                }
            } else if num < min {
                errors.push(format!("{path}: must be >= {min}"));
            }
        }
        if let Some(ex_min) = obj.get("exclusiveMinimum").and_then(as_f64)
            && num <= ex_min
        {
            errors.push(format!("{path}: must be > {ex_min}"));
        }
        if let Some(max) = obj.get("maximum").and_then(as_f64) {
            if obj.get("exclusiveMaximum").and_then(Value::as_bool) == Some(true) {
                if num >= max {
                    errors.push(format!("{path}: must be < {max}"));
                }
            } else if num > max {
                errors.push(format!("{path}: must be <= {max}"));
            }
        }
        if let Some(ex_max) = obj.get("exclusiveMaximum").and_then(as_f64)
            && num >= ex_max
        {
            errors.push(format!("{path}: must be < {ex_max}"));
        }
        if let Some(divisor) = obj.get("multipleOf").and_then(as_f64)
            && divisor > 0.0
        {
            let quotient = num / divisor;
            if !quotient.is_finite() || (quotient - quotient.round()).abs() > 1e-9 {
                errors.push(format!("{path}: must be a multiple of {divisor}"));
            }
        }
    }

    if let Some(Value::Array(subs)) = obj.get("allOf") {
        for sub in subs {
            validate_node(root, sub, instance, path, depth + 1, active_refs, errors);
        }
    }
    if let Some(Value::Array(subs)) = obj.get("anyOf")
        && !subs.is_empty()
        && !subs.iter().any(|sub| {
            let mut probe = Vec::new();
            validate_node(
                root,
                sub,
                instance,
                path,
                depth + 1,
                active_refs,
                &mut probe,
            );
            probe.is_empty()
        })
    {
        errors.push(format!("{path}: does not match any allowed schema variant"));
    }
    if let Some(Value::Array(subs)) = obj.get("oneOf") {
        let matches = subs
            .iter()
            .filter(|sub| {
                let mut probe = Vec::new();
                validate_node(
                    root,
                    sub,
                    instance,
                    path,
                    depth + 1,
                    active_refs,
                    &mut probe,
                );
                probe.is_empty()
            })
            .count();
        if matches != 1 {
            errors.push(format!(
                "{path}: expected exactly one schema variant to match (matched {matches})"
            ));
        }
    }
    if let Some(not_schema) = obj.get("not") {
        let mut probe = Vec::new();
        validate_node(
            root,
            not_schema,
            instance,
            path,
            depth + 1,
            active_refs,
            &mut probe,
        );
        if probe.is_empty() {
            errors.push(format!("{path}: matches forbidden 'not' schema"));
        }
    }
    if let Some(cond) = obj.get("if") {
        let mut probe = Vec::new();
        validate_node(
            root,
            cond,
            instance,
            path,
            depth + 1,
            active_refs,
            &mut probe,
        );
        let branch = if probe.is_empty() {
            obj.get("then")
        } else {
            obj.get("else")
        };
        if let Some(sub) = branch {
            validate_node(root, sub, instance, path, depth + 1, active_refs, errors);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_dap_schema_constraints_refs_and_combinators() {
        let schema = json!({
            "$defs": {
                "envMap": {
                    "type": "object",
                    "additionalProperties": { "type": "string" }
                }
            },
            "type": "object",
            "required": ["request", "program"],
            "properties": {
                "request": { "enum": ["launch", "attach"] },
                "program": { "type": "string", "minLength": 1 },
                "args": { "type": "array", "items": { "type": "string" } },
                "port": { "type": "integer", "minimum": 1, "maximum": 65535 },
                "stopOnEntry": { "type": "boolean" },
                "env": { "$ref": "#/$defs/envMap" },
                "mode": {
                    "oneOf": [
                        { "const": "debug" },
                        { "const": "release" }
                    ]
                }
            },
            "additionalProperties": false
        });

        assert!(
            validate(
                &schema,
                &json!({
                    "request": "launch",
                    "program": "/tmp/app",
                    "args": ["--flag"],
                    "port": 4711,
                    "stopOnEntry": true,
                    "env": { "RUST_LOG": "info" },
                    "mode": "debug"
                })
            )
            .is_ok()
        );

        let missing = validate(&schema, &json!({"request": "launch"})).unwrap_err();
        assert!(missing.to_string().contains("program"));

        let wrong_type =
            validate(&schema, &json!({"request": "launch", "program": 123})).unwrap_err();
        assert!(wrong_type.to_string().contains("$.program"));

        let bad_extra = validate(
            &schema,
            &json!({"request": "launch", "program": "app", "extra": 1}),
        )
        .unwrap_err();
        assert!(bad_extra.to_string().contains("unknown property"));

        let bad_port = validate(
            &schema,
            &json!({"request": "launch", "program": "app", "port": 70000}),
        )
        .unwrap_err();
        assert!(bad_port.to_string().contains("<= 65535"));
    }
}
