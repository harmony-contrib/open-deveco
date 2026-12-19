//! Decode ArkUI's independently delivered tree, snapshot and 3D layer packets.
use super::{archive, monotonic_millis};
use base64::{Engine, engine::general_purpose::STANDARD};
use open_deveco_core::{
    CoreError, CoreResult, InspectorEvent, InspectorSource, StateBindingEntry, UiInspectorNode,
    UiInspectorSnapshot, UiRect,
};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

fn invalid(text: &str) -> CoreError {
    CoreError::InvalidInput(format!("ArkUI: {text}"))
}

fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        _ => v.to_string(),
    }
}
fn field<'a>(v: &'a Value, keys: &[&str]) -> &'a Value {
    keys.iter().find_map(|k| v.get(*k)).unwrap_or(&Value::Null)
}
fn size(value: &Value) -> Option<u32> {
    let n = text(value).parse::<f64>().ok()?;
    (n.is_finite() && n > 0. && n <= (u32::MAX as f64)).then_some(n.round() as u32)
}

pub(super) fn debug_line(raw: &str) -> Option<InspectorSource> {
    let data = serde_json::from_str::<Value>(raw).ok();
    let s = data
        .as_ref()
        .and_then(|d| field(d, &["$line", "file", "path", "source"]).as_str())
        .unwrap_or(raw);
    let end = s.rfind(".ets")? + 4;
    let file = s[..end]
        .trim()
        .trim_start_matches("file://")
        .replace('\\', "/");
    let mut coords = s[end..]
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|n| n.parse::<u32>().ok());
    let line = coords.next().or_else(|| size(&data.as_ref()?["line"]))?;
    let column = coords
        .next()
        .or_else(|| size(&data.as_ref()?["column"]))
        .unwrap_or(1);
    (line > 0 && column > 0 && !file.contains('\0')).then_some(InspectorSource {
        file,
        line,
        column,
    })
}

fn bounds(v: &Value) -> Option<UiRect> {
    let bounds = text(v);
    let mut rect = UiRect::parse(&bounds)?;
    // RectF::ToBounds emits [left,top][right,bottom]. Older trees use x,y,w,h.
    if !bounds.contains('[') {
        rect.right = rect.left.checked_add(rect.right)?;
        rect.bottom = rect.top.checked_add(rect.bottom)?;
    }
    (!rect.is_empty()).then_some(rect)
}

/// An inspector reply uses strings such as Text[23] while the state
/// profiler transmits element objects. Tracked fields carry separate lists.
fn targets(refs: &Value) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    let mut add = |row: &Value| {
        let id = if row.is_object() {
            text(field(row, &["$ID", "id", "elmtId", "elementId"]))
        } else {
            text(row)
        };
        let id = id
            .rsplit_once('[')
            .and_then(|(_, tail)| tail.split_once(']'))
            .map(|(n, _)| n)
            .unwrap_or(&id);
        if !id.is_empty() && seen.insert(id.to_owned()) {
            ids.push(id.to_owned());
        }
    };
    if let Some(map) = refs.as_object() {
        if map.contains_key("propertyDependencies")
            || map.contains_key("trackPropertiesDependencies")
        {
            for row in refs["propertyDependencies"]
                .as_array()
                .into_iter()
                .flatten()
            {
                add(row);
            }
            for pair in refs["trackPropertiesDependencies"]
                .as_array()
                .into_iter()
                .flatten()
            {
                let list = pair.get("value").or_else(|| pair.get(1));
                for row in list.and_then(Value::as_array).into_iter().flatten() {
                    add(row);
                }
            }
        } else {
            ids.extend(map.keys().cloned());
        }
    } else {
        for row in refs.as_array().into_iter().flatten() {
            add(row);
        }
    }
    ids
}

fn bindings(v: &Value, owner: &str, out: &mut Vec<StateBindingEntry>) {
    let parsed;
    let v = if let Some(s) = v.as_str() {
        let Ok(value) = serde_json::from_str::<Value>(s) else {
            return;
        };
        parsed = value;
        &parsed
    } else {
        v
    };
    let rows = field(
        v,
        &[
            "stateVariables",
            "variables",
            "stateBindings",
            "observedPropertiesInfo",
            "observedProperties",
            "properties",
        ],
    );
    let rows = if rows.is_null() { v } else { rows };
    let mut add = |name: &str, row: &Value| {
        let variable = field(row, &["name", "variableName", "propertyName", "propName"])
            .as_str()
            .unwrap_or(name);
        if variable.is_empty() || out.len() >= 16_384 {
            return;
        }
        let refs = field(
            row,
            &[
                "componentIds",
                "dependentElmtIds",
                "dependentElementIds",
                "dependencies",
                "bindingIds",
                "dependentComponents",
            ],
        );
        let component_ids = targets(refs);
        let explicit = field(row, &["ownerId", "viewId", "componentId"]);
        let id = [explicit, &row["owningView"]["id"], &v["viewInfo"]["id"]]
            .into_iter()
            .find(|id| !id.is_null())
            .map(text)
            .unwrap_or_default();
        let decorator = text(field(
            row,
            &["decorator", "decoratorName", "stateType", "type"],
        ));
        let value = if row.is_object() {
            text(field(row, &["value", "currentValue", "propertyValue"]))
        } else {
            text(row)
        };
        out.push(StateBindingEntry {
            owner_id: if id.is_empty() { owner.into() } else { id },
            name: variable.into(),
            decorator,
            value,
            component_ids,
        });
    };
    if let Some(items) = rows.as_array() {
        for row in items {
            add("", row);
        }
    } else if let Some(obj) = rows.as_object() {
        if obj.contains_key("name") && obj.contains_key("value") {
            add("", rows);
        } else {
            for (name, row) in obj {
                add(name, row);
            }
        }
    }
}

fn node(v: &Value, depth: usize, rs: bool) -> UiInspectorNode {
    let attrs = field(v, &["$attrs", "attributes"]);
    let get = |keys: &[&str]| {
        let val = field(v, keys);
        if val.is_null() {
            field(attrs, keys)
        } else {
            val
        }
    };
    let image = get(&[
        "pixelMap",
        "pixelMapInfo",
        "imageSize",
        "intrinsicSize",
        "$pixelMap",
    ]);
    let pixel_map = size(&image["width"])
        .or_else(|| size(get(&["pixelMapWidth", "intrinsicWidth"])))
        .zip(size(&image["height"]).or_else(|| size(get(&["pixelMapHeight", "intrinsicHeight"]))));
    let raw_rect = get(&["$rect", "bounds", "rect"]);
    // The RS record labels the frame node selfId and the render-service
    // handle nodeID. Parent links use the frame node namespace.
    let component_id = if rs {
        get(&["selfId", "frameNodeId", "componentId", "$ID"])
    } else {
        &Value::Null
    };
    UiInspectorNode {
        id: text(if rs {
            get(&["nodeID", "rsNodeId", "id", "$ID"])
        } else {
            get(&["$ID", "id", "key"])
        }),
        widget_type: text(if rs {
            get(&["value", "$type", "name", "type"])
        } else {
            get(&["viewTag", "$type", "type"])
        }),
        text: text(get(&["text", "content", "label"])),
        attributes: attrs
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), text(v)))
            .collect(),
        rect: bounds(raw_rect),
        bounds: text(raw_rect),
        visible: !matches!(
            text(get(&["visible", "visibility"])).as_str(),
            "false" | "hidden" | "none" | "Visibility.Hidden" | "Visibility.None"
        ),
        clickable: text(get(&["clickable", "onClick"])) == "true",
        debug_line: debug_line(&text(get(&["$debugLine", "debugLine"]))),
        component_id: (!component_id.is_null()).then(|| text(component_id)),
        memory_bytes: text(get(&["memoryBytes", "memorySize", "nodeMemory", "$memory"]))
            .parse()
            .ok(),
        pixel_map,
        depth,
    }
}

fn tree(v: &Value, depth: usize, frame: &mut UiInspectorSnapshot, rs: bool) -> CoreResult<()> {
    if let Some(items) = v.as_array() {
        for item in items {
            tree(item, depth, frame, rs)?;
        }
        return Ok(());
    }
    if !v.is_object()
        || depth > super::MAX_INSPECTOR_DEPTH
        || frame.nodes.len() + frame.rs_nodes.len() >= 100_000
    {
        return Err(invalid("invalid inspector node"));
    }
    let entry = node(v, depth, rs);
    if rs {
        frame.rs_nodes.push(entry);
    } else {
        bindings(
            field(v, &["state", "$state", "stateBindings"]),
            &entry.id,
            &mut frame.bindings,
        );
        frame.nodes.push(entry);
    }
    if let Some(items) = field(v, &["$children", "children"]).as_array() {
        for item in items {
            tree(item, depth + 1, frame, rs)?;
        }
    }
    Ok(())
}

fn render_tree(v: &Value, frame: &mut UiInspectorSnapshot) -> CoreResult<()> {
    if v.is_null() {
        return Ok(());
    }
    frame.rs_nodes.clear();
    let Some(items) = v
        .as_array()
        .filter(|items| items.iter().any(|i| i.get("parentID").is_some()))
    else {
        return tree(v, 0, frame, true);
    };
    // RS recording delivers a flat list; parents are not guaranteed to arrive first.
    let ids = items
        .iter()
        .map(|n| text(&n["selfId"]))
        .collect::<HashSet<_>>();
    let mut children = HashMap::<String, Vec<&Value>>::new();
    for item in items {
        let p = text(&item["parentID"]);
        children
            .entry(if ids.contains(&p) { p } else { String::new() })
            .or_default()
            .push(item);
    }
    let mut stack = children
        .remove("")
        .unwrap_or_default()
        .into_iter()
        .rev()
        .map(|v| (v, 0))
        .collect::<Vec<_>>();
    while let Some((v, d)) = stack.pop() {
        if d > super::MAX_INSPECTOR_DEPTH || frame.rs_nodes.len() >= 100_000 {
            return Err(invalid("invalid RS tree"));
        }
        let n = node(v, d, true);
        if let Some(sub) = children.remove(n.component_id.as_ref().unwrap_or(&n.id)) {
            stack.extend(sub.into_iter().rev().map(|v| (v, d + 1)));
        }
        frame.rs_nodes.push(n);
    }
    if !children.is_empty() {
        return Err(invalid("cyclic RS tree"));
    }
    Ok(())
}

fn image(v: &Value) -> CoreResult<(Vec<u8>, u32, u32)> {
    let src = v["pixelMapBase64"]
        .as_str()
        .ok_or_else(|| invalid("missing PNG image"))?;
    let data = STANDARD
        .decode(src.strip_prefix("data:image/png;base64,").unwrap_or(src))
        .map_err(|_| invalid("invalid base64 image"))?;
    let (width, height) = archive::png(&data)?;
    Ok((data, width, height))
}

#[derive(Default)]
pub(super) struct Frame {
    pub snapshot: UiInspectorSnapshot,
    pub layer_parts: HashSet<u32>,
    pub total_parts: u32,
    pixels: u64,
    bytes: usize,
}
impl Frame {
    pub fn ingest(&mut self, v: &Value) -> CoreResult<()> {
        let s = &mut self.snapshot;
        // Layout Inspector wraps the normal tree together with window and frame IDs.
        let root = if v["type"] == "root" {
            v.get("content")
        } else {
            v.get("componentTree")
        };
        if let Some(root) =
            root.or_else(|| (v.get("$children").is_some() || v["$type"] == "root").then_some(v))
        {
            s.nodes.clear();
            s.bindings.clear();
            if s.screenshot_png.is_none() {
                s.screen_width = size(&root["width"]).unwrap_or_default();
                s.screen_height = size(&root["height"]).unwrap_or_default();
            }
            tree(root, 0, s, false)?;
        }
        render_tree(field(v, &["RSNode", "rsTree", "rsNodes"]), s)?;
        match v["type"].as_str().unwrap_or_default() {
            "snapShot" => {
                let (png, width, height) = image(v)?;
                s.screenshot_png = Some(png);
                s.screen_width = width;
                s.screen_height = height;
            }
            "3DLayers" => {
                self.total_parts = size(&v["totalParts"]).unwrap_or(1);
                self.layer_parts.insert(size(&v["partNum"]).unwrap_or(1));
                for item in v["content"].as_array().into_iter().flatten() {
                    let id = text(&item["$ID"]);
                    let (png, width, height) = image(item)?;
                    self.pixels += u64::from(width) * u64::from(height);
                    self.bytes += png.len();
                    if self.pixels > 64 * 1024 * 1024
                        || self.bytes > 48 * 1024 * 1024
                        || s.layers.len() >= 1024
                    {
                        return Err(invalid("layer limit exceeded"));
                    }
                    s.layers.insert(id, png);
                }
            }
            "stateBinding" | "StateBinding" | "arkuistate" => {
                bindings(&v["content"], &text(&v["ownerId"]), &mut s.bindings);
            }
            _ => {}
        }
        if let Some(events) = v.get("windowEvents").and_then(Value::as_array) {
            for e in events.iter().take(256) {
                s.events.push(event(e));
            }
        } else if v.get("eventType").is_some() {
            s.events.push(event(v));
        }
        Ok(())
    }
    pub fn finish(mut self) -> CoreResult<UiInspectorSnapshot> {
        let s = &mut self.snapshot;
        if s.nodes.is_empty() {
            return Err(invalid("no component tree received"));
        }
        let by_id = s
            .nodes
            .iter()
            .filter(|n| !n.id.is_empty())
            .map(|n| (n.id.as_str(), n))
            .collect::<BTreeMap<_, _>>();
        for n in &mut s.rs_nodes {
            if let Some(source) = n
                .component_id
                .as_ref()
                .and_then(|id| by_id.get(id.as_str()))
            {
                if n.rect.is_none() {
                    n.rect = source.rect;
                    n.bounds.clone_from(&source.bounds);
                }
                if n.debug_line.is_none() {
                    n.debug_line.clone_from(&source.debug_line);
                }
            }
        }
        s.captured_at_ms = monotonic_millis();
        Ok(self.snapshot)
    }
}

fn event(row: &Value) -> InspectorEvent {
    InspectorEvent {
        time: text(field(row, &["time", "timestamp"])),
        window_id: text(&row["windowId"]),
        event_type: text(&row["eventType"]),
        details: text(row),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn state_inspector_decodes_tracked_and_v2_view_dependencies() {
        let mut frame = Frame::default();
        let state = json!({
            "viewInfo":{"id":14},
            "observedPropertiesInfo":[
                {"propertyName":"count","decorator":"@State","value":3,"dependentElementIds":{
                    "mode":"Track Mode","propertyDependencies":["Text[20]"],
                    "trackPropertiesDependencies":[{"key":"count","value":["Text[20]",{"elementId":21}]}]}},
                {"propertyName":"title","decorator":"@Local","value":"Next","dependentElementIds":{
                    "mode":"v2","propertyDependencies":["Button[22]"]}}
            ]
        });
        frame
            .ingest(&json!({"$type":"root","$children":[{"$ID":14,"state":state.to_string()}]}))
            .unwrap();
        let entries = frame.finish().unwrap().bindings;
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].owner_id, "14");
        assert_eq!(entries[0].value, "3");
        assert_eq!(entries[0].component_ids, ["20", "21"]);
        assert_eq!(entries[1].component_ids, ["22"]);
    }
}
