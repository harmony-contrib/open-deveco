use super::invalid;
use open_deveco_core::{CoreResult, PreferencesEntry};
use roxmltree::{Document, Node};

fn document(xml: &str) -> CoreResult<Document<'_>> {
    let doc = Document::parse(xml).map_err(|e| invalid(&e.to_string()))?;
    if !matches!(doc.root_element().tag_name().name(), "preferences" | "map") {
        return Err(invalid("Unsupported preferences format"));
    }
    Ok(doc)
}

fn entry(node: Node<'_, '_>) -> Option<PreferencesEntry> {
    let key = node.attribute("key").or_else(|| node.attribute("name"))?;
    let kind = node.tag_name().name();
    let simple = !node.children().any(|c| c.is_element());
    let value = if simple {
        node.attribute("value")
            .or_else(|| node.text())
            .unwrap_or_default()
            .to_owned()
    } else {
        node.children()
            .filter(Node::is_element)
            .filter_map(|child| child.attribute("value").or_else(|| child.text()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    Some(PreferencesEntry {
        key: key.to_owned(),
        kind: kind.to_owned(),
        value,
        editable: simple
            && matches!(
                kind,
                "string" | "int" | "long" | "bool" | "boolean" | "float" | "double"
            ),
    })
}

pub(super) fn read(xml: &str) -> CoreResult<Vec<PreferencesEntry>> {
    Ok(document(xml)?
        .root_element()
        .children()
        .filter_map(entry)
        .collect())
}

pub(super) fn patch(xml: &str, original: &PreferencesEntry, value: &str) -> CoreResult<String> {
    let doc = document(xml)?;
    let mut matches = doc
        .root_element()
        .children()
        .filter(|n| entry(*n).is_some_and(|e| e.key == original.key));
    let node = matches
        .next()
        .ok_or_else(|| invalid("Preference removed"))?;
    if matches.next().is_some() || !original.editable || entry(node).as_ref() != Some(original) {
        return Err(invalid("Preference changed or read-only"));
    }
    let valid = match original.kind.as_str() {
        "string" => true,
        "int" => value.parse::<i32>().is_ok(),
        "long" => value.parse::<i64>().is_ok(),
        "bool" | "boolean" => matches!(value, "true" | "false"),
        "float" => value.parse::<f32>().is_ok_and(f32::is_finite),
        "double" => value.parse::<f64>().is_ok_and(f64::is_finite),
        _ => false,
    };
    if !valid || value.len() > 65536 {
        return Err(invalid("Invalid preference value"));
    }
    let escaped = value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
        .replace('\r', "&#13;")
        .replace('\n', "&#10;")
        .replace('\t', "&#9;");
    let mut out = xml.to_owned();
    if let Some(attr) = node.attribute_node("value") {
        out.replace_range(attr.range_value(), &escaped);
    } else if let Some(text) = node.first_child().filter(Node::is_text) {
        out.replace_range(text.range(), &escaped);
    } else if xml[node.range()].ends_with("/>") {
        let end = node.range().end;
        out.replace_range(end - 2..end, &format!(">{escaped}</{}>", original.kind));
    } else {
        let end = node.range().end - original.kind.len() - 3;
        out.insert_str(end, &escaped);
    }
    if out.len() > super::MAX_PREFS
        || !read(&out)?
            .iter()
            .any(|e| e.key == original.key && e.value == value)
    {
        return Err(invalid("Cannot represent preference value"));
    }
    Ok(out)
}

#[test]
fn typed_edits_preserve_xml_and_detect_concurrent_changes() {
    let xml = r#"<preferences version="1.0"><!-- note --><string key="s">a &amp; b</string><bool key="flag" value="true"/><string key="empty"/><string-array key="list"><string>x</string></string-array></preferences>"#;
    let items = read(xml).unwrap();
    assert_eq!(&items[0].value, "a & b");
    assert!(!items[3].editable);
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
}
