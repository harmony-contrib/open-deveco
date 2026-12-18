//! SDK command socket and full-frame wire formats.
use open_deveco_core::{
    PreviewDevice, PreviewDeviceProfile, PreviewFrame, PreviewInputEvent, PreviewRegion,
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
        PreviewDevice::Wearable => "wearable",
        _ => "phone",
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

pub(super) fn inspect(value: &Value, root: &Path) -> Vec<PreviewRegion> {
    let parsed;
    let tree = if let Some(s) = value.as_str() {
        let Ok(data) = serde_json::from_str::<Value>(s) else {
            return vec![];
        };
        parsed = data;
        &parsed
    } else {
        value
    };
    let mut pending = vec![tree];
    let mut regions = Vec::new();
    while let Some(node) = pending.pop() {
        if let Some(children) = node["$children"].as_array() {
            pending.extend(children.iter().rev());
        }
        let debug = &node["$debugLine"];
        let nested = debug
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok());
        let Some(line) = nested.as_ref().unwrap_or(debug)["$line"]
            .as_str()
            .or_else(|| debug.as_str())
        else {
            continue;
        };
        let Some((file, loc)) = line.trim_end_matches(')').rsplit_once('(') else {
            continue;
        };
        let Some((row, col)) = loc.split_once(':') else {
            continue;
        };
        let (Ok(line), Ok(column)) = (row.parse::<u32>(), col.parse::<u32>()) else {
            continue;
        };
        let file = file.replace('\\', "/");
        let path = Path::new(&file);
        if !file.ends_with(".ets")
            || path
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            continue;
        }
        let Some(rect) = node["$rect"].as_str() else {
            continue;
        };
        let Ok(values) = rect
            .split(',')
            .map(|s| s.trim().parse::<f32>())
            .collect::<Result<Vec<_>, _>>()
        else {
            continue;
        };
        let Ok(bounds) = <[f32; 4]>::try_from(values) else {
            continue;
        };
        if bounds.iter().all(|v| v.is_finite()) && bounds[2] > 0.0 && bounds[3] > 0.0 {
            regions.push(PreviewRegion {
                file: root.join(path),
                line,
                column,
                bounds,
            });
        }
    }
    regions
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
    fn inspector_keeps_nested_locations_inside_the_project() {
        let node =
            |s: &str| json!({"$rect":"10, 20, 80, 40","$debugLine":json!({"$line":s}).to_string()});
        let tree = json!({"$children":[node("../outside.ets(3:2)"),node("/tmp/a.ets(1:2)"),node("entry\\Index.ets(8:7)")]});
        let regions = inspect(&Value::String(tree.to_string()), Path::new("root"));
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
