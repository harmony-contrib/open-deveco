//! HarmonyOS JSON5 配置文件语法校验、Schema 检查、格式化、智能补全与 Hover 模块。

pub(crate) mod locate;
mod permissions;
mod schema;

use std::path::Path;

use open_deveco_core::{
    CompletionItem, CompletionKind, CoreError, CoreResult, Diagnostic, DiagnosticSeverity,
    HoverInfo, ResourceEntry, TextPosition, TextRange,
};
use serde_json::Value;

use locate::{ContextKind, CursorContext, Segment, ValueLocation};
use schema::{SchemaKind, schema_kind_for_path};

/// 校验 JSON5 语法及 HarmonyOS 工程配置文件 Schema，并输出精确行列号诊断。
pub fn lint_json5(path: &Path, content: &str) -> Vec<Diagnostic> {
    lint_json5_with(path, content, &[], None, None)
}

pub fn lint_json5_with(
    path: &Path,
    content: &str,
    resources: &[ResourceEntry],
    workspace_root: Option<&Path>,
    sdk_root: Option<&Path>,
) -> Vec<Diagnostic> {
    lint_with_plugins(path, content, resources, workspace_root, sdk_root, &[])
}
pub(crate) fn lint_with_plugins(
    path: &Path,
    content: &str,
    resources: &[ResourceEntry],
    workspace_root: Option<&Path>,
    sdk_root: Option<&Path>,
    extensions: &[open_deveco_core::plugin::Extension],
) -> Vec<Diagnostic> {
    let mut diags = Vec::new();
    let parsed: Value = match json5::from_str(content) {
        Ok(v) => v,
        Err(err) => {
            let (line, column) = extract_json5_error_pos(&err.to_string());
            diags.push(Diagnostic {
                file: path.to_path_buf(),
                line,
                column,
                severity: DiagnosticSeverity::Error,
                code: Some("json5-syntax".to_owned()),
                message: err.to_string(),
                range: None,
            });
            return diags;
        }
    };
    let locations = std::cell::LazyCell::new(|| locate::scan_objects(content));
    for ext in extensions.iter().filter(|e| {
        e.point == "json5.schema"
            && e.config["filename"]
                .as_str()
                .is_some_and(|name| path.file_name() == Some(name.as_ref()))
    }) {
        let Some(declaration) = ext.json5_schema() else {
            continue;
        };
        let Some(validator) = build_validator(&declaration.schema) else {
            log::warn!("Invalid plugin schema {}", ext.id);
            continue;
        };
        for error in validator.iter_errors(&parsed).take(100) {
            let pointer = locate::parse_pointer(&error.instance_path().to_string());
            let span = span_for_path(&locations, &pointer, &error);
            let (line, column) = span
                .as_ref()
                .map(|r| locate::line_col_1based(content, r.start))
                .unwrap_or((1, 1));
            diags.push(Diagnostic {
                file: path.to_owned(),
                line,
                column,
                severity: schema_severity(error.kind()),
                code: Some(ext.id.clone()),
                message: error.to_string(),
                range: span.map(|r| locate::range_of(content, &r)),
            });
        }
    }
    let Some(kind) = schema_kind_for_path(path, content) else {
        return diags;
    };
    let schema = schema::schema_for_with_sdk(kind, sdk_root);
    let schema = schema.as_ref();
    let locations = std::cell::LazyCell::force(&locations);

    let Some(validator) = build_validator(schema) else {
        return diags;
    };
    for error in validator.iter_errors(&parsed) {
        let pointer = error.instance_path().to_string();
        let segment_path = locate::parse_pointer(&pointer);
        let span = span_for_path(locations, &segment_path, &error);
        let (line, column) = span
            .as_ref()
            .map(|r| locate::line_col_1based(content, r.start))
            .unwrap_or((1, 1));
        let code = if matches!(
            error.kind(),
            jsonschema::error::ValidationErrorKind::Enum { .. }
        ) && pointer == "/module/type"
        {
            "ohos-module-type".to_owned()
        } else {
            kind.diagnostic_code().to_owned()
        };
        let message = format_schema_error(kind, error.kind(), &error.to_string());
        diags.push(Diagnostic {
            file: path.to_path_buf(),
            line,
            column,
            severity: schema_severity(error.kind()),
            code: Some(code),
            message,
            range: span.map(|r| locate::range_of(content, &r)),
        });
    }

    cross_checks(
        path,
        content,
        &parsed,
        locations,
        resources,
        workspace_root,
        &mut diags,
    );
    diags
}

pub fn format_json5(content: &str) -> CoreResult<String> {
    let value: Value = json5::from_str(content)
        .map_err(|err| CoreError::InvalidInput(format!("invalid JSON5: {err}")))?;
    let mut formatted = serde_json::to_string_pretty(&value)
        .map_err(|err| CoreError::Internal(format!("failed to format JSON5: {err}")))?;
    formatted.push('\n');
    Ok(formatted)
}

/// 按光标所在 JSON 对象层级补全键名、枚举值与资源引用。
pub fn complete_json5(path: &Path, content: &str, pos: TextPosition) -> Vec<CompletionItem> {
    complete_json5_with(path, content, pos, &[], None)
}

pub fn complete_json5_with(
    path: &Path,
    content: &str,
    pos: TextPosition,
    resources: &[ResourceEntry],
    sdk_root: Option<&Path>,
) -> Vec<CompletionItem> {
    let Some(kind) = schema_kind_for_path(path, content) else {
        return Vec::new();
    };
    let schema = schema::schema_for_with_sdk(kind, sdk_root);
    let schema = schema.as_ref();
    let offset = offset_at(content, pos);
    let Some(context) = locate::cursor_context(content, offset) else {
        return Vec::new();
    };
    let range = context_range(content, &context, offset);
    let prefix_lc = context.prefix.to_ascii_lowercase();
    let matches = |candidate: &str| {
        prefix_lc.is_empty() || candidate.to_ascii_lowercase().starts_with(&prefix_lc)
    };
    let mut items = Vec::new();
    match context.kind {
        ContextKind::Key => {
            let object_schema = schema_at_pointer(schema, &context.path);
            let Some(properties) = object_schema
                .and_then(|s| s.get("properties"))
                .and_then(Value::as_object)
            else {
                return Vec::new();
            };
            for (key, prop_schema) in properties {
                if !matches(key) {
                    continue;
                }
                let description = prop_schema
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let detail = prop_schema
                    .get("type")
                    .and_then(Value::as_str)
                    .map(|t| format!("{} · {t}", kind.id()))
                    .unwrap_or_else(|| kind.id().to_owned());
                let insert = if context.in_string {
                    format!("{key}\"")
                } else {
                    format!("\"{key}\": ")
                };
                items.push(CompletionItem {
                    label: key.clone(),
                    kind: CompletionKind::Property,
                    detail: Some(detail),
                    documentation: (!description.is_empty()).then_some(description),
                    insert_text: Some(insert),
                    range,
                    filter_text: None,
                    sort_text: None,
                });
            }
        }
        ContextKind::Value => {
            let value_schema = schema_at_pointer(schema, &context.path);
            let permission_context = context.path.len() >= 3
                && matches!(&context.path[context.path.len() - 3], Segment::Key(k) if k == "requestPermissions")
                && matches!(last_key(&context.path), Some("name"));
            if permission_context {
                for permission in schema::common_permissions() {
                    if !matches(permission) {
                        continue;
                    }
                    let insert = if context.in_string {
                        (*permission).to_owned()
                    } else {
                        format!("\"{permission}\"")
                    };
                    items.push(CompletionItem {
                        label: (*permission).to_owned(),
                        kind: CompletionKind::Property,
                        detail: Some("ohos.permission".to_owned()),
                        documentation: Some(format!(
                            "Common HarmonyOS system permission `{permission}`."
                        )),
                        insert_text: Some(insert),
                        range,
                        filter_text: None,
                        sort_text: None,
                    });
                }
                let mut seen = std::collections::HashSet::new();
                items.retain(|item| seen.insert(item.label.clone()));
                return items;
            }
            let Some(value_schema) = value_schema else {
                return Vec::new();
            };
            if let Some(enum_values) = value_schema.get("enum").and_then(Value::as_array) {
                let description = value_schema
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                for option in enum_values {
                    let Some(text) = enum_value_label(option) else {
                        continue;
                    };
                    if !matches(&text) {
                        continue;
                    }
                    let insert = if context.in_string {
                        text.clone()
                    } else {
                        format!("\"{text}\"")
                    };
                    items.push(CompletionItem {
                        label: text.clone(),
                        kind: CompletionKind::Property,
                        detail: Some(kind.id().to_owned()),
                        documentation: (!description.is_empty())
                            .then(|| format!("{text} — {description}")),
                        insert_text: Some(insert),
                        range,
                        filter_text: None,
                        sort_text: None,
                    });
                }
            } else if let Some(item_schema) = value_schema.get("items")
                && value_schema.get("type").and_then(Value::as_str) == Some("array")
                && let Some(enum_values) = item_schema.get("enum").and_then(Value::as_array)
            {
                let description = item_schema
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                for option in enum_values {
                    let Some(text) = enum_value_label(option) else {
                        continue;
                    };
                    if !matches(&text) {
                        continue;
                    }
                    let insert = if context.in_string {
                        text.clone()
                    } else {
                        format!("\"{text}\"")
                    };
                    items.push(CompletionItem {
                        label: text.clone(),
                        kind: CompletionKind::Property,
                        detail: Some(format!("{}[]", kind.id())),
                        documentation: (!description.is_empty())
                            .then(|| format!("{text} — {description}")),
                        insert_text: Some(insert),
                        range,
                        filter_text: None,
                        sort_text: None,
                    });
                }
            } else if is_resource_value_path(&context.path) {
                for mut item in resource_choices(content, &context.path, resources) {
                    item.range = range;
                    if !matches(&item.label) {
                        continue;
                    }
                    if !context.in_string
                        && !item.label.starts_with('"')
                        && !item.label.starts_with('\'')
                    {
                        item.insert_text = Some(format!(
                            "\"{}\"",
                            item.insert_text.unwrap_or(item.label.clone())
                        ));
                    }
                    items.push(item);
                }
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    items.retain(|item| seen.insert(item.label.clone()));
    items
}

/// 对 JSON5 键名或字段值提供 Schema 描述、枚举与资源信息。
pub fn hover_json5(
    path: &Path,
    content: &str,
    pos: TextPosition,
    resources: &[ResourceEntry],
    sdk_root: Option<&Path>,
) -> Option<HoverInfo> {
    let kind = schema_kind_for_path(path, content)?;
    let schema = schema::schema_for_with_sdk(kind, sdk_root);
    let schema = schema.as_ref();
    let offset = offset_at(content, pos);
    let locations = locate::scan_objects(content);
    let key_location = locate::path_at(&locations, offset, true);
    if let Some(location) = key_location {
        let parent = location.path.split_last().map(|(_, rest)| rest.to_vec())?;
        let key = last_key(&location.path)?;
        let prop = schema_at_pointer(schema, &parent)
            .and_then(|s| s.get("properties"))
            .and_then(|props| props.get(key))?;
        let description = prop
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("HarmonyOS configuration field");
        let mut text = format!("**{key}** — {description}");
        if let Some(enum_values) = prop.get("enum").and_then(Value::as_array) {
            let list: Vec<String> = enum_values.iter().filter_map(enum_value_label).collect();
            if !list.is_empty() {
                text.push_str("\n\nAllowed values: ");
                text.push_str(&list.join(", "));
            }
        }
        if let Some(enum_values) = prop
            .get("items")
            .and_then(|items| items.get("enum"))
            .and_then(Value::as_array)
        {
            let list: Vec<String> = enum_values.iter().filter_map(enum_value_label).collect();
            if !list.is_empty() {
                text.push_str("\n\nAllowed values: ");
                text.push_str(&list.join(", "));
            }
        }
        return Some(HoverInfo {
            contents: text,
            range: location.key.as_ref().map(|r| locate::range_of(content, r)),
        });
    }
    let location = locate::path_at(&locations, offset, false)?;
    let raw_value = location.value.clone();
    let value_schema = schema_at_pointer(schema, &location.path)?;
    let mut lines = Vec::new();
    if let Some(description) = value_schema.get("description").and_then(Value::as_str) {
        lines.push(description.to_owned());
    }
    if let Some(enum_values) = value_schema.get("enum").and_then(Value::as_array) {
        let list: Vec<String> = enum_values.iter().filter_map(enum_value_label).collect();
        if !list.is_empty() {
            lines.push(format!("Allowed values: {}", list.join(", ")));
        }
    }
    if let Some(enum_values) = value_schema
        .get("items")
        .and_then(|items| items.get("enum"))
        .and_then(Value::as_array)
    {
        let list: Vec<String> = enum_values.iter().filter_map(enum_value_label).collect();
        if !list.is_empty() {
            lines.push(format!("Allowed values: {}", list.join(", ")));
        }
    }
    let trimmed = content
        .get(raw_value.start..raw_value.end)
        .unwrap_or_default()
        .trim_matches(|c| matches!(c, '"' | '\'' | ' ' | '\n' | '\r' | '\t'));
    if is_resource_value_path(&location.path)
        && let Some(resource) = describe_resource_reference(trimmed, resources)
    {
        lines.push(resource);
    }
    if lines.is_empty() {
        return None;
    }
    Some(HoverInfo {
        contents: lines.join("\n\n"),
        range: Some(locate::range_of(content, &raw_value)),
    })
}

fn build_validator(schema: &Value) -> Option<jsonschema::Validator> {
    jsonschema::validator_for(schema).ok()
}

fn schema_severity(kind_err: &jsonschema::error::ValidationErrorKind) -> DiagnosticSeverity {
    use jsonschema::error::ValidationErrorKind;
    match kind_err {
        ValidationErrorKind::Required { .. } => DiagnosticSeverity::Warning,
        _ => DiagnosticSeverity::Error,
    }
}

fn format_schema_error(
    kind: SchemaKind,
    kind_err: &jsonschema::error::ValidationErrorKind,
    fallback: &str,
) -> String {
    use jsonschema::error::ValidationErrorKind;
    match kind_err {
        ValidationErrorKind::AdditionalProperties { unexpected } => {
            if unexpected.len() == 1 {
                format!(
                    "Unknown key '{}' in {} (not allowed by schema).",
                    unexpected[0],
                    kind.id()
                )
            } else {
                format!(
                    "Unknown keys {} in {} (not allowed by schema).",
                    unexpected
                        .iter()
                        .map(|k| format!("'{k}'"))
                        .collect::<Vec<_>>()
                        .join(", "),
                    kind.id()
                )
            }
        }
        ValidationErrorKind::Required { property } => {
            format!("Missing required field {} in {}.", property, kind.id())
        }
        ValidationErrorKind::Enum { options } => {
            let list = options
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(enum_value_label)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            if kind == SchemaKind::Module && fallback.contains("module.type") {
                format!("Unsupported module.type (expected {list}).")
            } else {
                format!("Invalid value: expected one of {list}.")
            }
        }
        ValidationErrorKind::Type { .. } => fallback.to_owned(),
        _ => fallback.to_owned(),
    }
}

fn enum_value_label(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn span_for_path(
    locations: &[ValueLocation],
    segments: &[Segment],
    error: &jsonschema::ValidationError<'_>,
) -> Option<std::ops::Range<usize>> {
    use jsonschema::error::ValidationErrorKind;
    match error.kind() {
        ValidationErrorKind::Required { property } => {
            let Some(property) = property.as_str() else {
                return locations
                    .iter()
                    .find(|l| l.path == segments)
                    .map(|l| l.value.clone());
            };
            let mut full = segments.to_vec();
            full.push(Segment::Key(property.to_owned()));
            if let Some(found) = locations.iter().find(|l| l.path == full) {
                return found.key.clone().or_else(|| Some(found.value.clone()));
            }
            locations
                .iter()
                .find(|l| l.path == segments)
                .map(|l| l.value.clone())
                .or_else(|| locations.first().map(|l| l.value.clone()))
        }
        ValidationErrorKind::AdditionalProperties { unexpected } => {
            if let Some(name) = unexpected.first() {
                let mut full = segments.to_vec();
                full.push(Segment::Key(name.clone()));
                if let Some(found) = locations.iter().find(|l| l.path == full) {
                    return found.key.clone().or_else(|| Some(found.value.clone()));
                }
            }
            locations
                .iter()
                .find(|l| l.path == segments)
                .map(|l| l.value.clone())
        }
        _ => locations
            .iter()
            .find(|l| l.path == segments)
            .map(|l| l.value.clone())
            .or_else(|| {
                locations
                    .iter()
                    .find(|l| l.path.starts_with(segments))
                    .map(|l| l.value.clone())
            })
            .or_else(|| locations.first().map(|l| l.value.clone())),
    }
}

fn schema_at_pointer<'a>(schema: &'a Value, path: &[Segment]) -> Option<&'a Value> {
    let mut current = schema;
    for segment in path {
        match segment {
            Segment::Key(key) => {
                if let Some(next) = current.get("properties").and_then(|p| p.get(key)) {
                    current = next;
                } else if let Some(next) = current
                    .get("additionalProperties")
                    .filter(|v| v.is_object())
                {
                    current = next;
                } else {
                    let next = current
                        .get("patternProperties")
                        .and_then(Value::as_object)
                        .and_then(|map| map.values().next())?;
                    current = next;
                }
            }
            Segment::Index(_) => {
                let items = current.get("items")?;
                current = items;
            }
        }
    }
    Some(current)
}

fn last_key(path: &[Segment]) -> Option<&str> {
    match path.last()? {
        Segment::Key(key) => Some(key),
        Segment::Index(_) => None,
    }
}

fn is_resource_value_path(path: &[Segment]) -> bool {
    let Some(key) = last_key(path) else {
        return false;
    };
    matches!(
        key,
        "icon"
            | "label"
            | "description"
            | "pages"
            | "routerMap"
            | "startWindowIcon"
            | "startWindowBackground"
            | "configuration"
            | "resource"
            | "reason"
            | "mainElement"
            | "startWindow"
    )
}

fn resource_choices(
    _content: &str,
    path: &[Segment],
    resources: &[ResourceEntry],
) -> Vec<CompletionItem> {
    let key = last_key(path).unwrap_or_default();
    let wanted_kind = match key {
        "icon" | "startWindowIcon" => Some("media"),
        "startWindowBackground" | "color" => Some("color"),
        "pages" | "routerMap" | "resource" => Some("profile"),
        "label" | "description" | "reason" | "startWindow" => Some("string"),
        _ => None,
    };
    let mut seen = std::collections::HashSet::new();
    let mut items = Vec::new();
    for entry in resources {
        if let Some(kind) = wanted_kind
            && !entry.kind.eq_ignore_ascii_case(kind)
            && !(kind == "media" && entry.kind.eq_ignore_ascii_case("rawfile"))
        {
            continue;
        }
        let reference = match wanted_kind {
            Some("media") => format!("$media:{}", entry.name),
            Some("color") => format!("$color:{}", entry.name),
            Some("profile") => format!("$profile:{}", entry.name),
            Some("string") => format!("$string:{}", entry.name),
            _ => entry.resource_expr.clone(),
        };
        if !seen.insert(reference.clone()) {
            continue;
        }
        items.push(CompletionItem {
            label: reference.clone(),
            kind: CompletionKind::Property,
            detail: Some(format!("$resource {}", entry.kind)),
            documentation: Some(format!(
                "[{}] {} = {} ({}:{})",
                entry.qualifier,
                entry.name,
                entry.value,
                entry.file_path.display(),
                entry.line
            )),
            insert_text: Some(reference),
            range: None,
            filter_text: None,
            sort_text: None,
        });
    }
    items
}

fn describe_resource_reference(value: &str, resources: &[ResourceEntry]) -> Option<String> {
    let (kind, name) = parse_resource_ref(value)?;
    let entries: Vec<&ResourceEntry> = resources
        .iter()
        .filter(|e| e.kind.eq_ignore_ascii_case(kind) && e.name == name)
        .collect();
    if entries.is_empty() {
        return Some(format!(
            "Resource `{value}` was not found in the workspace resource index."
        ));
    }
    let mut text = format!("Resource `{value}`:");
    for entry in entries {
        text.push_str(&format!(
            "\n- [{}] {} ({})",
            entry.qualifier,
            entry.value,
            entry.file_path.display()
        ));
    }
    Some(text)
}

fn parse_resource_ref(raw: &str) -> Option<(&str, &str)> {
    let trimmed = raw.trim().trim_matches(|c| matches!(c, '"' | '\''));
    let rest = trimmed.strip_prefix('$')?;
    let (kind, name) = rest.split_once(':')?;
    matches!(
        kind,
        "string" | "color" | "media" | "float" | "boolean" | "plural" | "profile" | "rawfile"
    )
    .then_some((kind, name))
}

fn context_range(content: &str, context: &CursorContext, offset: usize) -> Option<TextRange> {
    let start = context.token_start?;
    let start_offset = if context.in_string { start + 1 } else { start };
    Some(locate::range_of(content, &(start_offset..offset)))
}

fn offset_at(content: &str, pos: TextPosition) -> usize {
    let mut line = 0u32;
    let mut line_start = 0usize;
    for (offset, byte) in content.bytes().enumerate() {
        if line == pos.line {
            break;
        }
        if byte == b'\n' {
            line += 1;
            line_start = offset + 1;
        }
    }
    if line != pos.line {
        return content.len();
    }
    let line_end = content[line_start..]
        .find('\n')
        .map_or(content.len(), |end| line_start + end);
    let mut units = 0usize;
    for (byte, ch) in content[line_start..line_end].char_indices() {
        if units >= pos.column as usize {
            return line_start + byte;
        }
        units += ch.len_utf16();
    }
    line_end
}

fn extract_json5_error_pos(msg: &str) -> (u32, u32) {
    let mut line = 1u32;
    let mut col = 1u32;
    if let Some(lpos) = msg.find("line ") {
        let rest = &msg[lpos + 5..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<u32>() {
            line = n.max(1);
        }
    }
    if let Some(cpos) = msg.find("column ") {
        let rest = &msg[cpos + 7..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<u32>() {
            col = n.max(1);
        }
    }
    (line, col)
}

fn cross_checks(
    path: &Path,
    content: &str,
    parsed: &Value,
    locations: &[ValueLocation],
    resources: &[ResourceEntry],
    workspace_root: Option<&Path>,
    out: &mut Vec<Diagnostic>,
) {
    // `abilities[*].srcEntry` / `extensionAbilities[*].srcEntry` existence.
    if path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("module.json5"))
        && let Some(module) = parsed.get("module")
    {
        for section in ["abilities", "extensionAbilities"] {
            if let Some(items) = module.get(section).and_then(Value::as_array) {
                for (index, item) in items.iter().enumerate() {
                    let Some(src) = item.get("srcEntry").and_then(Value::as_str) else {
                        continue;
                    };
                    let exists = workspace_root.is_some_and(|root| {
                        let relative = src.trim_start_matches("./");
                        path.parent()
                            .map(|module_dir| module_dir.join(relative))
                            .into_iter()
                            .chain(std::iter::once(root.join(relative)))
                            .any(|candidate| candidate.is_file())
                    });
                    if workspace_root.is_some() && !exists {
                        let segments = vec![
                            Segment::Key("module".into()),
                            Segment::Key(section.into()),
                            Segment::Index(index),
                            Segment::Key("srcEntry".into()),
                        ];
                        let span = locations
                            .iter()
                            .find(|loc| loc.path == segments)
                            .map(|loc| loc.value.clone());
                        let (line, column) = span
                            .as_ref()
                            .map(|r| locate::line_col_1based(content, r.start))
                            .unwrap_or_else(|| locate::line_col_1based(content, 0));
                        out.push(Diagnostic {
                            file: path.to_path_buf(),
                            line,
                            column,
                            severity: DiagnosticSeverity::Warning,
                            code: Some("ohos-src-entry-missing".to_owned()),
                            message: format!(
                                "Ability source entry '{src}' does not exist relative to {}.",
                                path.display()
                            ),
                            range: span.as_ref().map(|r| locate::range_of(content, r)),
                        });
                    }
                }
            }
        }
    }

    // `$string:` / `$color:` / `$media:` references only are checked when a
    // workspace root is configured (otherwise files opened standalone in tests
    // would be flagged against an empty index).
    if !resources.is_empty() && workspace_root.is_some() {
        collect_resource_refs(
            parsed,
            &mut Vec::new(),
            locations,
            content,
            path,
            resources,
            out,
        );
    }

    // main_pages.json page files existence.
    if path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("main_pages.json"))
        && let Some(pages) = parsed.get("src").and_then(Value::as_array)
    {
        let Some(root) = workspace_root else {
            return;
        };
        let page_base = path
            .parent()
            .and_then(|profile_dir| profile_dir.parent())
            .and_then(|resources| resources.parent())
            .map(|main| main.join("ets"))
            .filter(|dir| dir.is_dir());
        for (index, page) in pages.iter().enumerate() {
            let Some(page_path) = page.as_str() else {
                continue;
            };
            let exists = page_base.as_ref().is_some_and(|base| {
                base.join(format!("{page_path}.ets")).is_file()
                    || base.join(format!("{page_path}.ts")).is_file()
            }) || root.join(format!("{page_path}.ets")).is_file()
                || root
                    .join("entry/src/main/ets")
                    .join(format!("{page_path}.ets"))
                    .is_file();
            if !exists {
                let segments = vec![Segment::Key("src".into()), Segment::Index(index)];
                let span = locations
                    .iter()
                    .find(|loc| loc.path == segments)
                    .map(|loc| loc.value.clone());
                let (line, column) = span
                    .as_ref()
                    .map(|r| locate::line_col_1based(content, r.start))
                    .unwrap_or_else(|| locate::line_col_1based(content, 0));
                out.push(Diagnostic {
                    file: path.to_path_buf(),
                    line,
                    column,
                    severity: DiagnosticSeverity::Warning,
                    code: Some("ohos-page-not-found".to_owned()),
                    message: format!(
                        "Page '{page_path}' was not found under the module ets directory."
                    ),
                    range: span.as_ref().map(|r| locate::range_of(content, r)),
                });
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_resource_refs(
    value: &Value,
    path: &mut Vec<Segment>,
    locations: &[ValueLocation],
    content: &str,
    file: &Path,
    resources: &[ResourceEntry],
    out: &mut Vec<Diagnostic>,
) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                path.push(Segment::Key(key.clone()));
                collect_resource_refs(child, path, locations, content, file, resources, out);
                path.pop();
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                path.push(Segment::Index(index));
                collect_resource_refs(child, path, locations, content, file, resources, out);
                path.pop();
            }
        }
        Value::String(raw) => {
            let Some((kind, name)) = parse_resource_ref(raw) else {
                return;
            };
            let known = resources
                .iter()
                .any(|entry| entry.kind.eq_ignore_ascii_case(kind) && entry.name == name);
            if known {
                return;
            }
            let span = locations
                .iter()
                .find(|loc| loc.path == *path)
                .map(|loc| loc.value.clone());
            let (line, column) = span
                .as_ref()
                .map(|r| locate::line_col_1based(content, r.start))
                .unwrap_or_else(|| locate::line_col_1based(content, 0));
            out.push(Diagnostic {
                file: file.to_path_buf(),
                line,
                column,
                severity: DiagnosticSeverity::Error,
                code: Some("APP_RESOURCE_NOT_FOUND".to_owned()),
                message: format!(
                    "Resource '{raw}' does not exist in the workspace resource index."
                ),
                range: span.as_ref().map(|r| locate::range_of(content, r)),
            });
        }
        _ => {}
    }
}

#[test]
fn plugin_schemas_are_scoped_and_locate_the_invalid_property() {
    let extension = open_deveco_core::plugin::Extension {
        point: "json5.schema".into(),
        id: "sample.rules".into(),
        version: 1,
        config: serde_json::json!({"filename":"custom.json5","schema":{"type":"object","properties":{"port":{"type":"integer"}},"required":["port"]}}),
        ..Default::default()
    };
    let lint = |name: &str, content: &str| {
        lint_with_plugins(
            Path::new(name),
            content,
            &[],
            None,
            None,
            std::slice::from_ref(&extension),
        )
    };
    let errors = lint("custom.json5", "{\n port:'invalid',\n}");
    assert_eq!(errors.len(), 1);
    assert_eq!(
        (errors[0].line, errors[0].code.as_deref()),
        (2, Some("sample.rules"))
    );
    assert!(lint("other.json5", "{}").is_empty());
    assert!(lint("custom.json5", "{port: 3}").is_empty());
    assert_eq!(lint("custom.json5", "{}").len(), 1);
}
