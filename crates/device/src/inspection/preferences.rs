use super::invalid;
use open_deveco_core::{CoreResult, PreferenceChange, PreferencesEntry};
use roxmltree::{Document, Node};
use serde_json::Value;

fn document(xml: &str) -> CoreResult<Document<'_>> {
    let doc = Document::parse(xml).map_err(|e| invalid(&e.to_string()))?;
    if !matches!(doc.root_element().tag_name().name(), "preferences" | "map") {
        return Err(invalid("Unsupported preferences format"));
    }
    Ok(doc)
}

fn scalar(kind: &str, value: &str) -> bool {
    match kind {
        "string" => true,
        "int" => value.parse::<i32>().is_ok(),
        "long" => value.parse::<i64>().is_ok(),
        "bool" | "boolean" => matches!(value, "true" | "false"),
        "float" => value.parse::<f32>().is_ok_and(f32::is_finite),
        "double" => value.parse::<f64>().is_ok_and(f64::is_finite),
        _ => false,
    }
}

fn element_kind(kind: &str) -> Option<&str> {
    match kind {
        "set" => Some("string"),
        _ => kind.strip_suffix("-array").filter(|k| {
            matches!(
                *k,
                "string" | "double" | "bool" | "boolean" | "int" | "long" | "float"
            )
        }),
    }
}

fn entry(node: Node<'_, '_>) -> Option<PreferencesEntry> {
    let key = node.attribute("key").or_else(|| node.attribute("name"))?;
    let kind = node.tag_name().name();
    let mut value = node
        .attribute("value")
        .or_else(|| node.text())
        .unwrap_or_default()
        .to_owned();
    let mut editable = scalar(kind, &value) && !node.children().any(|c| c.is_element());
    if let Some(item) = element_kind(kind) {
        let mut values = Vec::new();
        editable = !node.has_attribute("value");
        for child in node.children().filter(Node::is_element) {
            let raw = child
                .attribute("value")
                .or_else(|| child.text())
                .unwrap_or_default();
            editable &= child.has_tag_name(item)
                && scalar(item, raw)
                && !child.children().any(|n| n.is_element());
            values.push(if item == "string" {
                Value::from(raw)
            } else if let Ok(value) = serde_json::from_str(raw) {
                value
            } else {
                editable = false;
                Value::from(raw)
            });
        }
        value = Value::Array(values).to_string();
    }
    Some(PreferencesEntry {
        key: key.into(),
        kind: kind.into(),
        value,
        editable,
    })
}

pub(super) fn read(xml: &str) -> CoreResult<Vec<PreferencesEntry>> {
    Ok(document(xml)?
        .root_element()
        .children()
        .filter_map(entry)
        .collect())
}

fn escaped(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
        .replace('\r', "&#13;")
        .replace('\n', "&#10;")
        .replace('\t', "&#9;")
}

fn render(kind: &str, attr: &str, value: &str) -> CoreResult<String> {
    if value.len() > 65536 {
        return Err(invalid("Preference exceeds 64 KiB"));
    }
    if let Some(item) = element_kind(kind) {
        let items: Vec<Value> =
            serde_json::from_str(value).map_err(|_| invalid("Expected a JSON array"))?;
        let mut result = format!("<{kind}{attr}>");
        for val in items {
            if (item == "string") != val.is_string() {
                return Err(invalid("Wrong array element type"));
            }
            result.push_str(&render(
                item,
                "",
                &val.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| val.to_string()),
            )?);
        }
        return Ok(format!("{result}</{kind}>"));
    }
    if !scalar(kind, value) {
        return Err(invalid("Invalid preference value"));
    }
    let value = escaped(value);
    Ok(if kind == "string" {
        format!("<{kind}{attr}>{value}</{kind}>")
    } else {
        format!(r#"<{kind}{attr} value="{value}"/>"#)
    })
}

fn existing<'a, 'b>(root: Node<'a, 'b>, original: &PreferencesEntry) -> CoreResult<Node<'a, 'b>> {
    let mut matches = root
        .children()
        .filter(|n| entry(*n).is_some_and(|e| e.key == original.key));
    let node = matches
        .next()
        .ok_or_else(|| invalid("Preference removed"))?;
    if matches.next().is_some() || !original.editable || entry(node).as_ref() != Some(original) {
        return Err(invalid("Preference changed or read-only"));
    }
    Ok(node)
}

fn validated(out: String) -> CoreResult<String> {
    if out.len() > super::MAX_PREFS {
        return Err(invalid("Preferences exceed 4 MiB"));
    }
    document(&out)?;
    Ok(out)
}

pub(super) fn patch(xml: &str, original: &PreferencesEntry, value: &str) -> CoreResult<String> {
    let doc = document(xml)?;
    let node = existing(doc.root_element(), original)?;
    let mut out = xml.to_owned();
    let kind = &original.kind;
    let rendered = render(kind, "", value)?;
    if node.has_attribute("value") {
        let attr = node.attribute_node("value").unwrap();
        out.replace_range(attr.range_value(), &escaped(value));
    } else {
        let range = node.range();
        let content = if element_kind(kind).is_some() {
            &rendered[kind.len() + 2..rendered.len() - kind.len() - 3]
        } else {
            &escaped(value)
        };
        if xml[range.clone()].ends_with("/>") {
            out.replace_range(range.end - 2..range.end, &format!(">{content}</{kind}>"));
        } else {
            let end = range.end - kind.len() - 3;
            let start = node.first_child().map_or(end, |c| c.range().start);
            out.replace_range(start..end, content);
        }
    }
    validated(out)
}

pub(super) fn change(xml: &str, change: PreferenceChange) -> CoreResult<String> {
    let doc = document(xml)?;
    let root = doc.root_element();
    let mut out = xml.to_owned();
    match change {
        PreferenceChange::Delete(original) => {
            out.replace_range(existing(root, &original)?.range(), "")
        }
        PreferenceChange::Insert(item) => {
            if item.key.is_empty()
                || item.key.len() > 1024
                || root.children().filter_map(entry).any(|e| e.key == item.key)
            {
                return Err(invalid("Invalid or duplicate preference key"));
            }
            let tag = root.tag_name().name();
            let name = if tag == "map" { "name" } else { "key" };
            let node = render(
                &item.kind,
                &format!(" {name}=\"{}\"", escaped(&item.key)),
                &item.value,
            )?;
            let end = root.range().end;
            if xml[root.range()].ends_with("/>") {
                out.replace_range(end - 2..end, &format!(">{node}</{tag}>"));
            } else {
                out.insert_str(end - tag.len() - 3, &node);
            }
        }
    }
    validated(out)
}

#[test]
fn typed_edits_preserve_xml_and_detect_concurrent_changes() {
    let xml = r#"<preferences version="1.0"><!-- note --><string key="s">a &amp; b</string><bool key="flag" value="true"/><string key="empty"/><string-array key="list"><string>x</string></string-array></preferences>"#;
    let items = read(xml).unwrap();
    assert_eq!(&items[0].value, "a & b");
    assert!(items[3].editable);
    assert_eq!(
        patch(xml, &items[1], "false").unwrap(),
        xml.replace("true", "false")
    );
    assert!(patch(xml, &items[1], "no").is_err());
    let updated = patch(xml, &items[0], "<XML>").unwrap();
    assert!(updated.contains("&lt;XML&gt;"));
    assert!(patch(&updated, &items[0], "stale").is_err());
    assert_eq!(
        read(&patch(xml, &items[2], "new").unwrap()).unwrap()[2].value,
        "new"
    );
    let values = r#"["x, y","<&",""]"#;
    assert_eq!(
        read(&patch(xml, &items[3], values).unwrap()).unwrap()[3].value,
        values
    );
    assert!(patch(xml, &items[3], "[123]").is_err());
}

#[test]
fn insert_and_remove_typed_arrays() {
    let entry = PreferencesEntry {
        key: "x&\"".into(),
        kind: "bool-array".into(),
        value: "[true,false]".into(),
        editable: true,
    };
    let insert = PreferenceChange::Insert(entry.clone());
    let updated = change("<preferences/>", insert.clone()).unwrap();
    assert_eq!(read(&updated).unwrap(), vec![entry.clone()]);
    assert!(change(&updated, insert).is_err());
    assert_eq!(
        change(&updated, PreferenceChange::Delete(entry)).unwrap(),
        "<preferences></preferences>"
    );
}
