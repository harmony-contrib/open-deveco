//! SDK command socket and full-frame wire formats.
use open_deveco_core::{
    InspectorSource, PreviewDevice, PreviewDeviceProfile, PreviewFrame, PreviewInputEvent,
    PreviewRegion, UiInspectorNode, UiRect,
};
use serde_json::{Value, json};
use std::{
    io::{self, Cursor},
    path::{Component, Path},
};

pub(super) const MAX_PACKET: usize = 40 + 3000 * 3000 * 4;
pub(super) fn invalid(why: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}

pub(super) fn frame(bytes: &[u8], version: u64) -> io::Result<PreviewFrame> {
    if bytes.len() <= 40
        || bytes.len() > MAX_PACKET
        || !bytes.starts_with(&0x12345678u32.to_be_bytes())
    {
        return Err(invalid("invalid preview frame header"));
    }
    let dim = |start: usize| -> io::Result<u32> {
        let n = u32::from_be_bytes(bytes[start..start + 4].try_into().unwrap());
        if !(1..=3000).contains(&n) {
            return Err(invalid("invalid preview frame dimensions"));
        }
        Ok(n)
    };
    let (screen_width, screen_height, width, height) = (dim(4)?, dim(8)?, dim(12)?, dim(16)?);
    let payload = &bytes[40..];
    let size = (width * height * 4) as usize;
    // Raw pixels have no signature. The first pixel can itself begin
    // with a JPEG or PNG signature, so use the negotiated size for RGBA.
    let rgba = if payload.len() == size && bytes[20..22] == [0, 0] {
        payload.into()
    } else {
        let mut image = image::ImageReader::new(Cursor::new(payload)).with_guessed_format()?;
        if !matches!(
            image.format(),
            Some(image::ImageFormat::Jpeg | image::ImageFormat::Png)
        ) {
            return Err(invalid("unsupported preview encoding"));
        }
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(width);
        limits.max_image_height = Some(height);
        limits.max_alloc = Some(128 * 1024 * 1024);
        image.limits(limits);
        let decoded = image.decode().map_err(invalid)?;
        if decoded.width() != width || decoded.height() != height {
            return Err(invalid("preview bitmap dimensions do not match header"));
        }
        decoded.into_rgba8().into_raw().into()
    };
    Ok(PreviewFrame {
        version,
        screen_width,
        screen_height,
        width,
        height,
        rgba,
    })
}

pub(super) fn device(p: &PreviewDeviceProfile) -> &'static str {
    match p.device {
        PreviewDevice::Tablet => "tablet",
        PreviewDevice::TwoInOne => "2in1",
        PreviewDevice::Wearable | PreviewDevice::SquareWearable => "wearable",
        PreviewDevice::Tv => "tv",
        PreviewDevice::Car => "car",
        _ => "phone",
    }
}

pub(super) fn fold_status(device: PreviewDevice) -> &'static str {
    match device {
        PreviewDevice::Folded => "fold",
        PreviewDevice::HalfFolded => "half_fold",
        PreviewDevice::Unfolded => "unfold",
        _ => "unknown",
    }
}

pub(super) fn command(name: &str, kind: &str, args: Value) -> Vec<u8> {
    let mut bytes = json!({"version":"1.0.1","type":kind,"command":name,"args":args})
        .to_string()
        .into_bytes();
    bytes.push(0);
    bytes
}

// HarmonyOS key events use hardware codes for printable keyboard keys.
// Reserve the input-method message for characters with no hardware key.
fn printable(c: char) -> Option<(u32, bool)> {
    if c.is_ascii_alphabetic() {
        return Some((
            2017 + c.to_ascii_lowercase() as u32 - 'a' as u32,
            c.is_ascii_uppercase(),
        ));
    }
    const PAIRS: &[(u32, &str, &str)] = &[
        (2000, "0123456789", ")!@#$%^&*("),
        (2043, ",.", "<>"),
        (2050, " ", ""),
        (2056, "`-=[]\\;'/", "~_+{}|:\"?"),
    ];
    for &(code, plain, shift) in PAIRS {
        if let Some(idx) = plain.find(c) {
            return Some((code + idx as u32, false));
        }
        if let Some(idx) = shift.find(c) {
            return Some((code + idx as u32, true));
        }
    }
    None
}

pub(super) fn input(event: PreviewInputEvent, lite: bool, width: u32, height: u32) -> Vec<u8> {
    use PreviewInputEvent::*;
    let mut out = Vec::new();
    let mut action = |name: &str, args| out.extend(command(name, "action", args));
    let point = |x: u32, y: u32| json!({"x":x.min(width-1),"y":y.min(height-1)});
    match event {
        Press(x, y) => action("MousePress", point(x, y)),
        Release(x, y) => action("MouseRelease", point(x, y)),
        Move(x, y) => action("MouseMove", point(x, y)),
        Scroll { delta, .. } if lite => action("CrownRotate", json!({"rotate":delta})),
        Scroll { x, y, delta } => {
            // The SDK expects pointer axis begin/update/end with vertical
            // wheel rotation (degrees) in slot 1 of the 13-axis array.
            let rotation = f64::from(delta) / 3.;
            for phase in [5, 6, 7] {
                let mut axes = [0.; 13];
                if phase == 6 {
                    axes[1] = rotation;
                }
                action(
                    "PointEvent",
                    json!({
                        "x":x.min(width-1),"y":y.min(height-1),"button":-1,
                        "action":phase,"sourceType":1,"sourceTool":7,
                        "axisValues":axes,"pressedButtons":[]
                    }),
                );
            }
        }
        Text(text) if !lite => {
            for c in text.chars().take(1024) {
                if let Some((code, shift)) = printable(c) {
                    let codes = if shift { vec![2047, code] } else { vec![code] };
                    for key_action in [0, 1] {
                        action(
                            "KeyPress",
                            json!({"isInputMethod":false,"keyCode":code,"keyAction":key_action,"pressedCodes":codes,"keyString":c.to_string()}),
                        );
                    }
                } else {
                    action(
                        "KeyPress",
                        json!({"isInputMethod":true,"codePoint":c as u32}),
                    );
                }
            }
        }
        Key { key, down } if !lite => {
            let code = match key.as_str() {
                "Enter" => 2054,
                "Backspace" => 2055,
                "Tab" => 2049,
                "Delete" => 2071,
                "ArrowUp" => 2012,
                "ArrowDown" => 2013,
                "ArrowLeft" => 2014,
                "ArrowRight" => 2015,
                "Escape" if down => {
                    action("BackClicked", json!({}));
                    return out;
                }
                _ => return out,
            };
            action(
                "KeyPress",
                json!({"isInputMethod":false,"keyCode":code,"keyAction":if down{0}else{1},"pressedCodes":[code],"keyString":""}),
            );
        }
        _ => {}
    }
    out
}

fn location(debug: &Value, root: &Path) -> Option<InspectorSource> {
    let nested = debug
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let line = nested.as_ref().unwrap_or(debug)["$line"]
        .as_str()
        .or_else(|| debug.as_str())?;
    let (file, loc) = line.trim_end_matches(')').rsplit_once('(')?;
    let (row, col) = loc.split_once(':')?;
    let file = file.replace('\\', "/");
    let path = Path::new(&file);
    if !file.ends_with(".ets")
        || file.contains(':')
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    Some(InspectorSource {
        file: root.join(path).to_str()?.to_owned(),
        line: row.parse().ok()?,
        column: col.parse().ok()?,
    })
}

fn bounds(value: &Value) -> Option<[f32; 4]> {
    let mut pieces = value
        .as_str()?
        .split(',')
        .map(|s| s.trim().parse::<f32>().ok());
    let mut rect = [0.; 4];
    for v in &mut rect {
        *v = pieces.next()??;
    }
    (pieces.next().is_none()
        && rect.iter().all(|v| v.is_finite() && v.abs() < 1_000_000.)
        && rect[2] > 0.
        && rect[3] > 0.)
        .then_some(rect)
}

fn string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

pub(super) fn inspect(tree: &Value, root: &Path) -> (Vec<UiInspectorNode>, Vec<PreviewRegion>) {
    let mut pending = vec![(tree, 0)];
    let mut components = Vec::new();
    let mut regions = Vec::new();
    while let Some((node, depth)) = pending.pop() {
        if !node.is_object() {
            continue;
        }
        if let Some(children) = node["$children"].as_array() {
            pending.extend(children.iter().rev().map(|child| (child, depth + 1)));
        }
        let source = location(&node["$debugLine"], root);
        let bounds = bounds(&node["$rect"]);
        if let (Some(pos), Some(bounds)) = (&source, bounds) {
            regions.push(PreviewRegion {
                file: pos.file.clone().into(),
                line: pos.line,
                column: pos.column,
                bounds,
            });
        }
        let attrs = &node["$attrs"];
        let parsed = attrs
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok());
        let attrs = parsed.as_ref().unwrap_or(attrs);
        components.push(UiInspectorNode {
            id: string(&node["$ID"]),
            widget_type: string(&node["$type"]),
            depth,
            text: string(&attrs["content"]),
            visible: !matches!(
                attrs["visibility"].as_str(),
                Some("hidden" | "none" | "Visibility.Hidden" | "Visibility.None")
            ),
            bounds: string(&node["$rect"]),
            rect: bounds.map(|[x, y, w, h]| UiRect {
                left: x.floor() as i32,
                top: y.floor() as i32,
                right: (x + w).ceil() as i32,
                bottom: (y + h).ceil() as i32,
            }),
            debug_line: source,
            attributes: attrs
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| (k.clone(), string(v)))
                .collect(),
            ..Default::default()
        });
    }
    (components, regions)
}

#[cfg(test)]
mod tests {
    use super::PreviewInputEvent::*;
    use super::*;
    fn packet(payload: &[u8], version: u16) -> Vec<u8> {
        let mut bytes = vec![0; 40];
        for (chunk, n) in bytes.chunks_mut(4).zip([0x12345678u32, 8, 4, 2, 1]) {
            chunk.copy_from_slice(&n.to_be_bytes());
        }
        bytes[20..22].copy_from_slice(&version.to_be_bytes());
        bytes.extend_from_slice(payload);
        bytes
    }
    #[test]
    fn decodes_raw_and_lite_jpeg_preserving_input_geometry() {
        let pixels = [255, 216, 255, 255, 40, 50, 60, 255];
        let f = frame(&packet(&pixels, 0), 6).unwrap();
        assert_eq!(
            (
                f.version,
                f.screen_width,
                f.screen_height,
                f.width,
                f.height
            ),
            (6, 8, 4, 2, 1)
        );
        assert_eq!(&*f.rgba, pixels);
        let mut buf = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut buf)
            .encode(&[120; 6], 2, 1, image::ExtendedColorType::Rgb8)
            .unwrap();
        let f = frame(&packet(&buf, 2), 7).unwrap();
        assert_eq!(f.rgba.len(), 8);
        assert_eq!(f.rgba[3], 255);
        let mut bad = packet(&buf, 2);
        bad[15] = 1;
        assert!(frame(&bad, 7).is_err());
    }

    #[test]
    fn rejects_truncated_and_invalid_frames_before_allocation() {
        let data = packet(&[0; 8], 0);
        for end in 0..data.len() {
            assert!(frame(&data[..end], 1).is_err());
        }
        for pos in [0, 4, 8, 12, 16] {
            let mut bad = data.clone();
            bad[pos] = 255;
            assert!(frame(&bad, 1).is_err());
        }
    }

    fn actions(event: PreviewInputEvent, lite: bool) -> Vec<Value> {
        let bytes = input(event, lite, 200, 400);
        if !bytes.is_empty() {
            assert_eq!(bytes.last(), Some(&0));
        }
        bytes
            .split(|b| *b == 0)
            .filter(|b| !b.is_empty())
            .map(|b| serde_json::from_slice(b).unwrap())
            .collect()
    }

    #[test]
    fn forwards_bounded_touch_scroll_and_unicode_input() {
        assert_eq!(
            actions(Press(999, 2), false)[0]["args"],
            json!({"x":199,"y":2})
        );
        let stroke = actions(
            Scroll {
                x: 11,
                y: 65,
                delta: 200,
            },
            false,
        );
        assert_eq!(stroke[0]["command"], "PointEvent");
        assert_eq!(stroke[0]["args"]["action"], 5);
        assert_eq!(stroke[1]["args"]["axisValues"][1], json!(200. / 3.));
        assert_eq!(stroke[2]["args"]["action"], 7);
        assert_eq!(
            actions(
                Scroll {
                    x: 11,
                    y: 65,
                    delta: 2
                },
                true
            )[0]["command"],
            "CrownRotate"
        );
        let key = actions(Text("A".into()), false);
        assert_eq!(key[0]["args"]["pressedCodes"], json!([2047, 2017]));
        assert_eq!(key[0]["args"]["keyAction"], 0);
        assert_eq!(key[1]["args"]["keyAction"], 1);
        let keys = actions(Text("字🦀".into()), false);
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[1]["args"]["codePoint"], '🦀' as u32);
        assert_eq!(
            actions(
                Key {
                    key: "Backspace".into(),
                    down: true
                },
                false
            )[0]["args"]["keyCode"],
            2055
        );
        assert!(actions(Text("hi".into()), true).is_empty());
    }

    #[test]
    fn inspector_keeps_unmapped_ancestors_and_attributes() {
        let tree = json!({"$type":"root","$children":[{"$type":"Column","$ID":7,
            "$attrs":{"padding":{"left":"8vp"}},"$children":[{"$ID":"9","$type":"Text",
            "$rect":"1,2,3,4","$attrs":"{\"content\":\"ok\"}","$debugLine":"Home.ets(2:3)"}]}]});
        let (nodes, regions) = inspect(&tree, Path::new("root"));
        assert_eq!(nodes.len(), 3);
        assert_eq!(nodes[1].id, "7");
        assert_eq!(nodes[1].attributes[0].1, r#"{"left":"8vp"}"#);
        assert_eq!(nodes[2].depth, 2);
        assert_eq!(nodes[2].text, "ok");
        assert_eq!(nodes[2].rect.unwrap().right, 4);
        assert_eq!(regions.len(), 1);
    }

    #[test]
    fn inspector_keeps_nested_locations_inside_the_project() {
        let node =
            |s: &str| json!({"$rect":"10, 20, 80, 40","$debugLine":json!({"$line":s}).to_string()});
        let tree = json!({"$children":[node("../outside.ets(3:2)"),node("/tmp/a.ets(1:2)"),node("entry\\Index.ets(8:7)")]});
        let (components, regions) = inspect(&tree, Path::new("root"));
        assert_eq!(components.len(), 4);
        assert!(components[1].debug_line.is_none());
        assert_eq!(regions.len(), 1);
        assert_eq!(
            regions[0],
            PreviewRegion {
                file: "root/entry/Index.ets".into(),
                line: 8,
                column: 7,
                bounds: [10., 20., 80., 40.]
            }
        );
    }
}
