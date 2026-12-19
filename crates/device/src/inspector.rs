//! ArkUI Inspector (`uitest dumpLayout`) 与设备 FaultLog（`/data/log/faultlog/faultlogger`）解析与拉取模块。

mod archive;
mod channel;
mod frame;
pub(super) use archive::{load, save};
pub(super) use channel::watch;

use std::collections::BTreeMap;

use open_deveco_core::{
    CoreError, CoreResult, FaultLogSummary, ToolchainSettings, UiInspectorNode,
    UiInspectorSnapshot, UiRect,
};

use crate::hdc;

const DEVICE_LAYOUT_PATH: &str = "/data/local/tmp/opendeveco_layout.json";
pub(super) const FAULTLOGGER_DIR: &str = "/data/log/faultlog/faultlogger";
const MAX_JSON_DEPTH: usize = 2048;
const MAX_INSPECTOR_DEPTH: usize = 128;
const FAULTLOG_EXCERPT_LINES: usize = 40;
const FAULTLOG_EXCERPT_MAX_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq)]
enum JsonValue {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

impl JsonValue {
    fn as_attr_string(&self) -> String {
        match self {
            Self::Null => "null".to_owned(),
            Self::Bool(b) => {
                if *b {
                    "true".to_owned()
                } else {
                    "false".to_owned()
                }
            }
            Self::Number(n) => n.clone(),
            Self::String(s) => s.clone(),
            Self::Array(_) | Self::Object(_) => format_compact_json(self),
        }
    }

    fn as_text_opt(&self) -> Option<String> {
        match self {
            Self::Null => Some(String::new()),
            Self::Bool(b) => Some(if *b { "true" } else { "false" }.to_owned()),
            Self::Number(n) => Some(n.clone()),
            Self::String(s) => Some(s.clone()),
            Self::Array(_) | Self::Object(_) => None,
        }
    }
}

fn format_compact_json(val: &JsonValue) -> String {
    let mut out = String::new();
    write_compact_json(val, &mut out, 0);
    out
}

fn write_compact_json(val: &JsonValue, out: &mut String, depth: usize) {
    if depth > 64 {
        out.push_str("...");
        return;
    }
    match val {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsonValue::Number(n) => out.push_str(n),
        JsonValue::String(s) => {
            out.push('"');
            for ch in s.chars() {
                match ch {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if (c as u32) < 0x20 => {
                        out.push_str(&format!("\\u{:04x}", c as u32));
                    }
                    c => out.push(c),
                }
            }
            out.push('"');
        }
        JsonValue::Array(items) => {
            out.push('[');
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_compact_json(item, out, depth + 1);
            }
            out.push(']');
        }
        JsonValue::Object(entries) => {
            out.push('{');
            for (idx, (k, v)) in entries.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_compact_json(&JsonValue::String(k.clone()), out, depth + 1);
                out.push(':');
                write_compact_json(v, out, depth + 1);
            }
            out.push('}');
        }
    }
}

enum ParseFrame {
    Array(Vec<JsonValue>),
    Object {
        entries: Vec<(String, JsonValue)>,
        current_key: String,
    },
}

struct JsonParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(raw: &'a str) -> Self {
        let stripped = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
        Self {
            src: stripped,
            bytes: stripped.as_bytes(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_root(&mut self) -> CoreResult<JsonValue> {
        self.skip_ws();
        if self.pos >= self.bytes.len() {
            return Err(CoreError::InvalidInput(
                "empty uitest layout JSON".to_owned(),
            ));
        }

        let mut frames: Vec<ParseFrame> = Vec::new();
        let root = 'outer: loop {
            self.skip_ws();
            let mut produced = match self.peek() {
                Some(b'{') => {
                    if frames.len() >= MAX_JSON_DEPTH {
                        return Err(CoreError::InvalidInput(format!(
                            "uitest layout JSON exceeds maximum nesting depth ({MAX_JSON_DEPTH})"
                        )));
                    }
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b'}') {
                        self.pos += 1;
                        JsonValue::Object(Vec::new())
                    } else {
                        let key = self.parse_string()?;
                        self.skip_ws();
                        if self.peek() != Some(b':') {
                            return Err(CoreError::InvalidInput(format!(
                                "expected ':' after JSON object key at byte {}",
                                self.pos
                            )));
                        }
                        self.pos += 1;
                        frames.push(ParseFrame::Object {
                            entries: Vec::new(),
                            current_key: key,
                        });
                        continue 'outer;
                    }
                }
                Some(b'[') => {
                    if frames.len() >= MAX_JSON_DEPTH {
                        return Err(CoreError::InvalidInput(format!(
                            "uitest layout JSON exceeds maximum nesting depth ({MAX_JSON_DEPTH})"
                        )));
                    }
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b']') {
                        self.pos += 1;
                        JsonValue::Array(Vec::new())
                    } else {
                        frames.push(ParseFrame::Array(Vec::new()));
                        continue 'outer;
                    }
                }
                Some(b'"') => JsonValue::String(self.parse_string()?),
                Some(b't') => {
                    self.expect_literal(b"true")?;
                    JsonValue::Bool(true)
                }
                Some(b'f') => {
                    self.expect_literal(b"false")?;
                    JsonValue::Bool(false)
                }
                Some(b'n') => {
                    self.expect_literal(b"null")?;
                    JsonValue::Null
                }
                Some(b'-' | b'0'..=b'9') => JsonValue::Number(self.parse_number()?),
                Some(b) => {
                    return Err(CoreError::InvalidInput(format!(
                        "unexpected byte '{}' in uitest layout JSON at byte {}",
                        b as char, self.pos
                    )));
                }
                None => {
                    return Err(CoreError::InvalidInput(
                        "unexpected end of uitest layout JSON".to_owned(),
                    ));
                }
            };

            while let Some(top) = frames.last_mut() {
                match top {
                    ParseFrame::Array(items) => {
                        items.push(produced);
                        self.skip_ws();
                        match self.peek() {
                            Some(b',') => {
                                self.pos += 1;
                                continue 'outer;
                            }
                            Some(b']') => {
                                self.pos += 1;
                                let Some(ParseFrame::Array(completed)) = frames.pop() else {
                                    unreachable!()
                                };
                                produced = JsonValue::Array(completed);
                            }
                            _ => {
                                return Err(CoreError::InvalidInput(format!(
                                    "expected ',' or ']' in JSON array at byte {}",
                                    self.pos
                                )));
                            }
                        }
                    }
                    ParseFrame::Object {
                        entries,
                        current_key,
                    } => {
                        let key = std::mem::take(current_key);
                        entries.push((key, produced));
                        self.skip_ws();
                        match self.peek() {
                            Some(b',') => {
                                self.pos += 1;
                                self.skip_ws();
                                *current_key = self.parse_string()?;
                                self.skip_ws();
                                if self.peek() != Some(b':') {
                                    return Err(CoreError::InvalidInput(format!(
                                        "expected ':' after JSON object key at byte {}",
                                        self.pos
                                    )));
                                }
                                self.pos += 1;
                                continue 'outer;
                            }
                            Some(b'}') => {
                                self.pos += 1;
                                let Some(ParseFrame::Object {
                                    entries: completed, ..
                                }) = frames.pop()
                                else {
                                    unreachable!()
                                };
                                produced = JsonValue::Object(completed);
                            }
                            _ => {
                                return Err(CoreError::InvalidInput(format!(
                                    "expected ',' or '}}' in JSON object at byte {}",
                                    self.pos
                                )));
                            }
                        }
                    }
                }
            }

            break 'outer produced;
        };

        self.skip_ws();
        if self.pos < self.bytes.len() {
            return Err(CoreError::InvalidInput(format!(
                "unexpected trailing token in uitest layout JSON at byte {}",
                self.pos
            )));
        }
        Ok(root)
    }

    fn expect_literal(&mut self, lit: &[u8]) -> CoreResult<()> {
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(CoreError::InvalidInput(format!(
                "invalid JSON literal at byte {}",
                self.pos
            )))
        }
    }

    fn parse_string(&mut self) -> CoreResult<String> {
        if self.peek() != Some(b'"') {
            return Err(CoreError::InvalidInput(format!(
                "expected '\"' at byte {}",
                self.pos
            )));
        }
        self.pos += 1;
        let mut out = String::new();
        let mut chunk_start = self.pos;

        while let Some(b) = self.peek() {
            if b == b'"' {
                out.push_str(&self.src[chunk_start..self.pos]);
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                out.push_str(&self.src[chunk_start..self.pos]);
                self.pos += 1;
                let esc = self.peek().ok_or_else(|| {
                    CoreError::InvalidInput(
                        "unterminated escape sequence in JSON string".to_owned(),
                    )
                })?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if !self.bytes[self.pos..].starts_with(b"\\u") {
                                return Err(CoreError::InvalidInput(
                                    "unpaired high UTF-16 surrogate in JSON string".to_owned(),
                                ));
                            }
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(CoreError::InvalidInput(
                                    "invalid low UTF-16 surrogate in JSON string".to_owned(),
                                ));
                            }
                            let cp =
                                0x10000 + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                            let ch = char::from_u32(cp).ok_or_else(|| {
                                CoreError::InvalidInput("invalid Unicode code point".to_owned())
                            })?;
                            out.push(ch);
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            return Err(CoreError::InvalidInput(
                                "unpaired low UTF-16 surrogate in JSON string".to_owned(),
                            ));
                        } else {
                            let ch = char::from_u32(code as u32).ok_or_else(|| {
                                CoreError::InvalidInput("invalid Unicode scalar value".to_owned())
                            })?;
                            out.push(ch);
                        }
                    }
                    other => {
                        return Err(CoreError::InvalidInput(format!(
                            "invalid JSON escape '\\{}'",
                            other as char
                        )));
                    }
                }
                chunk_start = self.pos;
                continue;
            }
            if b < 0x20 {
                return Err(CoreError::InvalidInput(format!(
                    "unescaped control character 0x{b:02x} in JSON string"
                )));
            }
            self.pos += 1;
        }

        Err(CoreError::InvalidInput(
            "unterminated JSON string".to_owned(),
        ))
    }

    fn parse_hex4(&mut self) -> CoreResult<u16> {
        if self.pos + 4 > self.bytes.len() {
            return Err(CoreError::InvalidInput(
                "incomplete \\uXXXX escape in JSON string".to_owned(),
            ));
        }
        let hex_slice = &self.src[self.pos..self.pos + 4];
        let val = u16::from_str_radix(hex_slice, 16).map_err(|_| {
            CoreError::InvalidInput(format!("invalid \\uXXXX hex escape '\\u{hex_slice}'"))
        })?;
        self.pos += 4;
        Ok(val)
    }

    fn parse_number(&mut self) -> CoreResult<String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(CoreError::InvalidInput(format!(
                        "leading zero in JSON number at byte {start}"
                    )));
                }
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => {
                return Err(CoreError::InvalidInput(format!(
                    "invalid JSON number at byte {start}"
                )));
            }
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(CoreError::InvalidInput(format!(
                    "missing fraction digits in JSON number at byte {start}"
                )));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(CoreError::InvalidInput(format!(
                    "missing exponent digits in JSON number at byte {start}"
                )));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        Ok(self.src[start..self.pos].to_owned())
    }
}

fn parse_bool_value(val: &JsonValue) -> Option<bool> {
    match val {
        JsonValue::Bool(b) => Some(*b),
        JsonValue::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        },
        JsonValue::Number(n) => match n.trim() {
            "1" => Some(true),
            "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

struct ExtractedNodeFields<'a> {
    attr_map: BTreeMap<String, String>,
    raw_vals: BTreeMap<&'a str, &'a JsonValue>,
    children: Option<&'a [JsonValue]>,
}

fn extract_node_fields<'a>(
    entries: &'a [(String, JsonValue)],
) -> CoreResult<ExtractedNodeFields<'a>> {
    let mut attr_map = BTreeMap::new();
    let mut raw_vals: BTreeMap<&'a str, &'a JsonValue> = BTreeMap::new();
    let mut nested_attrs: Option<&'a [(String, JsonValue)]> = None;
    let mut children: Option<&'a [JsonValue]> = None;

    for (k, v) in entries {
        match k.as_str() {
            "attributes" => match v {
                JsonValue::Object(inner) => nested_attrs = Some(inner.as_slice()),
                JsonValue::Null => {}
                _ => {
                    return Err(CoreError::InvalidInput(
                        "'attributes' field must be a JSON object".to_owned(),
                    ));
                }
            },
            "children" => match v {
                JsonValue::Array(kids) => children = Some(kids.as_slice()),
                JsonValue::Null => {}
                _ => {
                    return Err(CoreError::InvalidInput(
                        "'children' field must be a JSON array".to_owned(),
                    ));
                }
            },
            other => {
                attr_map.insert(k.clone(), v.as_attr_string());
                raw_vals.insert(other, v);
            }
        }
    }

    if let Some(inner) = nested_attrs {
        for (k, v) in inner {
            attr_map.insert(k.clone(), v.as_attr_string());
            raw_vals.insert(k.as_str(), v);
        }
    }

    Ok(ExtractedNodeFields {
        attr_map,
        raw_vals,
        children,
    })
}

fn lookup_text(raw_vals: &BTreeMap<&str, &JsonValue>, keys: &[&str]) -> String {
    for key in keys {
        if let Some(val) = raw_vals.get(key)
            && let Some(text) = val.as_text_opt()
            && !text.is_empty()
        {
            return text;
        }
    }
    String::new()
}

fn flatten_uitest_node(
    entries: &[(String, JsonValue)],
    depth: usize,
    out: &mut Vec<UiInspectorNode>,
) -> CoreResult<()> {
    let ExtractedNodeFields {
        attr_map,
        raw_vals,
        children,
    } = extract_node_fields(entries)?;

    let is_empty_node = attr_map.is_empty();
    if is_empty_node {
        match children {
            None | Some([]) => return Ok(()),
            Some(kids) if depth == 0 => {
                for kid in kids {
                    let JsonValue::Object(kid_entries) = kid else {
                        return Err(CoreError::InvalidInput(
                            "child node in 'children' must be a JSON object".to_owned(),
                        ));
                    };
                    flatten_uitest_node(kid_entries, 0, out)?;
                }
                return Ok(());
            }
            Some(_) => {}
        }
    }

    let id = lookup_text(&raw_vals, &["id", "key"]);
    let widget_type = lookup_text(
        &raw_vals,
        &["type", "widget_type", "widgetType", "component"],
    );
    let text = lookup_text(&raw_vals, &["text"]);
    let bounds = lookup_text(&raw_vals, &["bounds", "origBounds"]);
    let rect = UiRect::parse(&bounds);
    let clickable = raw_vals
        .get("clickable")
        .and_then(|v| parse_bool_value(v))
        .unwrap_or(false);
    let visible = raw_vals
        .get("visible")
        .and_then(|v| parse_bool_value(v))
        .unwrap_or(true);
    let attributes: Vec<(String, String)> = attr_map.into_iter().collect();

    out.push(UiInspectorNode {
        id,
        widget_type,
        text,
        bounds,
        rect,
        clickable,
        visible,
        depth,
        debug_line: frame::debug_line(&lookup_text(&raw_vals, &["$debugLine", "debugLine"])),
        attributes,
        ..Default::default()
    });

    if let Some(kids) = children
        && !kids.is_empty()
    {
        if depth >= MAX_INSPECTOR_DEPTH {
            log::warn!("UI inspector layout tree truncated at max depth {MAX_INSPECTOR_DEPTH}");
            return Ok(());
        }
        for kid in kids {
            let JsonValue::Object(kid_entries) = kid else {
                return Err(CoreError::InvalidInput(
                    "child node in 'children' must be a JSON object".to_owned(),
                ));
            };
            flatten_uitest_node(kid_entries, depth + 1, out)?;
        }
    }

    Ok(())
}

/// 解析 OpenHarmony `uitest dumpLayout` 层级 JSON 为扁平有序的 `UiInspectorNode` 列表。
///
/// 兼容带 `"attributes"` / `"children"` 的标准 `uitest` 输出以及扁平/直接字段写法，
/// 并限制最大递归深度以防止异常超深 JSON 导致栈溢出。
pub fn parse_uitest_layout_json(raw: &str) -> CoreResult<Vec<UiInspectorNode>> {
    let mut parser = JsonParser::new(raw);
    let root = parser.parse_root()?;
    let mut out = Vec::new();

    match root {
        JsonValue::Object(entries) => {
            flatten_uitest_node(&entries, 0, &mut out)?;
        }
        JsonValue::Array(items) => {
            for item in items {
                let JsonValue::Object(entries) = item else {
                    return Err(CoreError::InvalidInput(
                        "root array elements in uitest layout JSON must be objects".to_owned(),
                    ));
                };
                flatten_uitest_node(&entries, 0, &mut out)?;
            }
        }
        _ => {
            return Err(CoreError::InvalidInput(
                "uitest layout JSON root must be an object or array".to_owned(),
            ));
        }
    }

    Ok(out)
}

/// Parse a `bounds` string such as `[x1,y1][x2,y2]` into a pixel rectangle.
pub fn parse_bounds(bounds: &str) -> Option<UiRect> {
    UiRect::parse(bounds)
}

/// Return the index of the deepest visible node containing `(x, y)`.
pub fn hit_test_ui_layout(nodes: &[UiInspectorNode], x: i32, y: i32) -> Option<usize> {
    open_deveco_core::hit_test_ui_nodes(nodes, x, y)
}

fn monotonic_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default()
}

// Inspector and Screen Mirroring may capture concurrently.
pub(super) fn capture_image(
    hdc: &std::path::Path,
    device_id: &str,
) -> CoreResult<image::DynamicImage> {
    let remote = format!(
        "/data/local/tmp/opendeveco_screen_{}.jpeg",
        uuid::Uuid::new_v4()
    );
    let dir = tempfile::tempdir().map_err(|err| {
        CoreError::ProcessFailed(format!("failed to create screenshot temp dir: {err}"))
    })?;
    let local = dir.path().join("screen.jpeg");

    log::debug!("Capturing device screenshot on '{}'", device_id);
    let capture = hdc::exec_hdc_shell(hdc, device_id, &["snapshot_display", "-f", &remote], true);
    if let Err(err) = capture {
        let _ = hdc::exec_hdc_shell(hdc, device_id, &["rm", "-f", &remote], false);
        return Err(CoreError::ProcessFailed(format!(
            "snapshot_display failed on device '{device_id}': {err}"
        )));
    }

    let recv = hdc::exec_hdc_raw(
        hdc,
        device_id,
        &["file", "recv", &remote, &local.to_string_lossy()],
    );
    let removed = hdc::exec_hdc_shell(hdc, device_id, &["rm", "-f", &remote], true);
    recv?;
    removed?;

    let raw = std::fs::read(&local).map_err(|err| {
        CoreError::ProcessFailed(format!(
            "failed to read received screenshot {}: {err}",
            local.display()
        ))
    })?;
    if raw.is_empty() {
        return Err(CoreError::ProcessFailed(format!(
            "snapshot_display produced an empty file at {remote}"
        )));
    }

    let decoded = image::load_from_memory(&raw).map_err(|err| {
        CoreError::ProcessFailed(format!(
            "failed to decode screenshot from device '{device_id}': {err}"
        ))
    })?;
    Ok(decoded)
}

/// Pull a device screenshot into memory, normalized to PNG bytes with its
/// pixel dimensions. The device-side temporary file is always removed.
fn capture_screenshot(hdc: &std::path::Path, device_id: &str) -> CoreResult<(Vec<u8>, u32, u32)> {
    let decoded = capture_image(hdc, device_id)?;
    let (width, height) = (decoded.width(), decoded.height());
    let mut png = Vec::new();
    decoded
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|err| {
            CoreError::ProcessFailed(format!(
                "failed to encode screenshot PNG for device '{device_id}': {err}"
            ))
        })?;
    Ok((png, width, height))
}

/// Capture the layout tree and a device screenshot as one snapshot.
pub fn capture_ui_inspector(
    toolchain: &ToolchainSettings,
    device_id: &str,
) -> CoreResult<UiInspectorSnapshot> {
    let hdc = hdc::resolve_hdc(toolchain)?;
    let nodes = dump_ui_layout_with_hdc(&hdc, device_id)?;
    // A device screenshot is supplementary: keep the layout tree usable when
    // snapshot_display is unavailable or decoding fails.
    let (screenshot_png, width, height) = match capture_screenshot(&hdc, device_id) {
        Ok((png, width, height)) => (Some(png), width, height),
        Err(err) => {
            log::warn!("UI inspector screenshot unavailable on '{device_id}': {err}");
            let (width, height) = nodes
                .first()
                .and_then(|node| node.rect)
                .map(|rect| (rect.right.max(0) as u32, rect.bottom.max(0) as u32))
                .unwrap_or((0, 0));
            (None, width, height)
        }
    };
    Ok(UiInspectorSnapshot {
        nodes,
        screenshot_png,
        screen_width: width,
        screen_height: height,
        captured_at_ms: monotonic_millis(),
        ..Default::default()
    })
}

/// 调用 `hdc [-t <id>] shell uitest dumpLayout -p /data/local/tmp/opendeveco_layout.json`
/// 并读取解析设备当前页面的 ArkUI 布局节点树。
pub fn dump_ui_layout(
    toolchain: &ToolchainSettings,
    device_id: &str,
) -> CoreResult<Vec<UiInspectorNode>> {
    let hdc = hdc::resolve_hdc(toolchain)?;
    dump_ui_layout_with_hdc(&hdc, device_id)
}

fn dump_ui_layout_with_hdc(
    hdc: &std::path::Path,
    device_id: &str,
) -> CoreResult<Vec<UiInspectorNode>> {
    log::info!(
        "Dumping ArkUI layout on device '{}' via uitest dumpLayout",
        device_id
    );
    let _ = hdc::exec_hdc_shell(
        hdc,
        device_id,
        &["uitest", "dumpLayout", "-p", DEVICE_LAYOUT_PATH],
        true,
    )?;

    let raw = hdc::exec_hdc_shell(hdc, device_id, &["cat", DEVICE_LAYOUT_PATH], false)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::ProcessFailed(format!(
            "uitest dumpLayout produced empty file at {DEVICE_LAYOUT_PATH}"
        )));
    }

    let first_non_ws = trimmed.chars().next().unwrap_or_default();
    if first_non_ws != '{' && first_non_ws != '[' {
        let first_line = trimmed.lines().next().unwrap_or(trimmed).trim();
        return Err(CoreError::ProcessFailed(format!(
            "failed to read {DEVICE_LAYOUT_PATH} from device: {first_line}"
        )));
    }

    parse_uitest_layout_json(&raw).map_err(|err| {
        CoreError::ProcessFailed(format!(
            "failed to parse uitest layout JSON from device '{device_id}': {err}"
        ))
    })
}

fn classify_faultlog_kind(file_name: &str) -> Option<&'static str> {
    let lower = file_name.trim().to_ascii_lowercase();
    if lower.starts_with("jscrash") {
        Some("jscrash")
    } else if lower.starts_with("cppcrash") {
        Some("cppcrash")
    } else if lower.starts_with("appfreeze") {
        Some("appfreeze")
    } else if lower.starts_with("syswarning") || lower.starts_with("sys_warning") {
        Some("syswarning")
    } else {
        None
    }
}

/// 解析 `hdc shell ls -1t /data/log/faultlog/faultlogger` 输出，识别并返回 `(文件名, 故障类型)` 列表。
pub fn parse_faultlog_listing(ls_output: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for raw_line in ls_output.lines() {
        let line = raw_line.trim();
        if line.is_empty()
            || line == "."
            || line == ".."
            || line.starts_with("total ")
            || line.starts_with("ls:")
            || line.to_ascii_lowercase().starts_with("[fail]")
        {
            continue;
        }
        let token = line.split_whitespace().last().unwrap_or("");
        if token.ends_with('/') {
            continue;
        }
        let file_name = token.rsplit('/').next().unwrap_or("").trim();
        if file_name.is_empty() {
            continue;
        }
        if let Some(kind) = classify_faultlog_kind(file_name) {
            out.push((file_name.to_owned(), kind.to_owned()));
        }
    }
    out
}

fn is_valid_ymdhms(year: u32, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> bool {
    (1970..=2100).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour <= 23
        && min <= 59
        && sec <= 59
}

fn format_14_digits(digits: &str) -> Option<String> {
    if digits.len() < 14 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let y: u32 = digits[0..4].parse().ok()?;
    let m: u32 = digits[4..6].parse().ok()?;
    let d: u32 = digits[6..8].parse().ok()?;
    let hh: u32 = digits[8..10].parse().ok()?;
    let mm: u32 = digits[10..12].parse().ok()?;
    let ss: u32 = digits[12..14].parse().ok()?;
    if !is_valid_ymdhms(y, m, d, hh, mm, ss) {
        return None;
    }
    Some(format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}"))
}

/// 从 FaultLog 文件名中提取并格式化时间戳（如 `20261216094210` -> `2026-12-16 09:42:10`）。
pub fn extract_faultlog_timestamp(file_name: &str) -> String {
    let tokens: Vec<&str> = file_name
        .trim()
        .split(['-', '_', '.'])
        .filter(|t| !t.is_empty())
        .collect();

    // 优先匹配末尾的 14~17 位紧凑时间戳（YYYYMMDDHHMMSS[mmm]）
    for &tok in tokens.iter().rev() {
        if (14..=17).contains(&tok.len())
            && tok.bytes().all(|b| b.is_ascii_digit())
            && let Some(base) = format_14_digits(&tok[..14])
        {
            return if tok.len() == 17 {
                format!("{base}.{}", &tok[14..17])
            } else {
                base
            };
        }
    }

    // 兼容 YYYYMMDD-HHMMSS 两段式
    for pair in tokens.windows(2).rev() {
        if pair[0].len() == 8 && pair[1].len() == 6 {
            let combined = format!("{}{}", pair[0], pair[1]);
            if let Some(ts) = format_14_digits(&combined) {
                return ts;
            }
        }
    }

    // 兼容 YYYY-MM-DD-HH-MM-SS 六段式
    for win in tokens.windows(6).rev() {
        if win[0].len() == 4 && win[1..].iter().all(|s| s.len() == 2) {
            let combined = format!(
                "{}{}{}{}{}{}",
                win[0], win[1], win[2], win[3], win[4], win[5]
            );
            if let Some(ts) = format_14_digits(&combined) {
                return ts;
            }
        }
    }

    String::new()
}

fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

/// 从 FaultLog 文件前若干行内容中提取结构化摘要与原文节选。
pub fn build_faultlog_summary(name: &str, kind: &str, content: &str) -> FaultLogSummary {
    let normalized = content.replace("\r\n", "\n");
    let excerpt_lines: Vec<&str> = normalized.lines().take(FAULTLOG_EXCERPT_LINES).collect();
    let raw_excerpt = truncate_utf8(
        excerpt_lines.join("\n").trim_end(),
        FAULTLOG_EXCERPT_MAX_BYTES,
    );

    let mut timestamp = extract_faultlog_timestamp(name);
    let mut module_name = String::new();
    let mut reason = String::new();
    let mut error_name = String::new();
    let mut error_msg = String::new();
    let mut stack_top = String::new();
    let mut first_non_empty = String::new();

    for raw_line in &excerpt_lines {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if first_non_empty.is_empty() {
            first_non_empty = line.to_owned();
        }
        if stack_top.is_empty() && (line.starts_with("at ") || line.starts_with("#0")) {
            stack_top = line.to_owned();
        }
        if let Some((key, val)) = line.split_once(':') {
            let key_lower = key.trim().to_ascii_lowercase();
            let val_trimmed = val.trim();
            if val_trimmed.is_empty() {
                continue;
            }
            match key_lower.as_str() {
                "timestamp" | "happen time" | "time" if timestamp.is_empty() => {
                    timestamp = val_trimmed.to_owned();
                }
                "module name" | "process name" | "package name" if module_name.is_empty() => {
                    module_name = val_trimmed.to_owned();
                }
                "reason" if reason.is_empty() => {
                    reason = val_trimmed.to_owned();
                }
                "error name" if error_name.is_empty() => {
                    error_name = val_trimmed.to_owned();
                }
                "error message" if error_msg.is_empty() => {
                    error_msg = val_trimmed.to_owned();
                }
                _ => {}
            }
        }
    }

    let core_summary = if !reason.is_empty() && !error_msg.is_empty() && reason != error_msg {
        format!("{reason}: {error_msg}")
    } else if !error_name.is_empty() && !error_msg.is_empty() && error_name != error_msg {
        format!("{error_name}: {error_msg}")
    } else if !reason.is_empty() {
        reason
    } else if !error_msg.is_empty() {
        error_msg
    } else if !error_name.is_empty() {
        error_name
    } else if !stack_top.is_empty() {
        stack_top
    } else if !first_non_empty.is_empty() {
        first_non_empty
    } else {
        "(empty faultlog)".to_owned()
    };

    let summary_full = if !module_name.is_empty() && !core_summary.contains(&module_name) {
        format!("[{module_name}] {core_summary}")
    } else {
        core_summary
    };

    FaultLogSummary {
        name: name.to_owned(),
        kind: kind.to_owned(),
        timestamp,
        summary: truncate_utf8(&summary_full, 240),
        raw_excerpt,
    }
}

fn valid_log_name(name: &str) -> bool {
    classify_faultlog_kind(name).is_some()
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-:@+".contains(&b))
}

pub(super) fn read_fault_log_full(
    tc: &ToolchainSettings,
    device: &str,
    name: &str,
) -> CoreResult<String> {
    if !valid_log_name(name) || device.trim().is_empty() || device.starts_with('-') {
        return Err(CoreError::InvalidInput("Invalid FaultLog target".into()));
    }
    let path = format!("{FAULTLOGGER_DIR}/{name}");
    let out = hdc::exec_hdc_shell(&hdc::resolve_hdc(tc)?, device, &["cat", &path], false)?;
    if out.trim().is_empty()
        || out.trim_start().starts_with("cat:")
        || out.trim_start().starts_with("[Fail]")
    {
        return Err(CoreError::ProcessFailed(format!(
            "FaultLog {name}: {}",
            out.trim()
        )));
    }
    Ok(out)
}

/// 列举并拉取设备 `/data/log/faultlog/faultlogger` 中最近 `limit` 条 FaultLog 摘要。
pub fn pull_fault_logs(
    toolchain: &ToolchainSettings,
    device_id: &str,
    limit: usize,
) -> CoreResult<Vec<FaultLogSummary>> {
    if limit == 0 {
        return Ok(Vec::new());
    }

    let hdc = hdc::resolve_hdc(toolchain)?;
    let ls_output =
        match hdc::exec_hdc_shell(&hdc, device_id, &["ls", "-1t", FAULTLOGGER_DIR], false) {
            Ok(out) => {
                let lower = out.to_ascii_lowercase();
                if lower.contains("no such file or directory") {
                    return Ok(Vec::new());
                }
                if lower.contains("permission denied") {
                    let first_line = out.trim().lines().next().unwrap_or(out.trim());
                    return Err(CoreError::ProcessFailed(format!(
                        "failed to list {FAULTLOGGER_DIR}: {first_line}"
                    )));
                }
                out
            }
            Err(err) => {
                let lower = err.to_string().to_ascii_lowercase();
                if lower.contains("no such file or directory") {
                    return Ok(Vec::new());
                }
                return Err(err);
            }
        };

    let entries = parse_faultlog_listing(&ls_output);
    let mut results = Vec::new();

    for (file_name, kind) in entries.into_iter().take(limit) {
        if !valid_log_name(&file_name) {
            continue;
        }
        let remote_path = format!("{FAULTLOGGER_DIR}/{file_name}");
        let content = match hdc::exec_hdc_shell(
            &hdc,
            device_id,
            &["head", "-n", "40", &remote_path],
            false,
        ) {
            Ok(out) => {
                let lower = out.to_ascii_lowercase();
                if (lower.contains("inaccessible or not found")
                    || lower.contains("command not found"))
                    && !lower.contains(&remote_path.to_ascii_lowercase())
                {
                    hdc::exec_hdc_shell(&hdc, device_id, &["cat", &remote_path], false)?
                } else if lower.contains("no such file or directory")
                    && lower.contains(&remote_path.to_ascii_lowercase())
                {
                    log::warn!("FaultLog file vanished before read: {remote_path}");
                    continue;
                } else {
                    out
                }
            }
            Err(err) => {
                let lower = err.to_string().to_ascii_lowercase();
                if lower.contains("no such file or directory") {
                    log::warn!("FaultLog file vanished before read: {remote_path}");
                    continue;
                }
                if lower.contains("inaccessible") || lower.contains("command not found") {
                    hdc::exec_hdc_shell(&hdc, device_id, &["cat", &remote_path], false)?
                } else {
                    return Err(err);
                }
            }
        };

        if content
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("cat:")
            && content
                .to_ascii_lowercase()
                .contains("no such file or directory")
        {
            continue;
        }

        results.push(build_faultlog_summary(&file_name, &kind, &content));
    }

    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_arkui_uitest_layout_tree() {
        let json = r#"{
            "attributes": {
                "id": "root_win",
                "type": "root",
                "text": "",
                "bounds": "[0,0][1260,2720]",
                "clickable": "false",
                "visible": "true",
                "hostWindowId": "15"
            },
            "children": [
                {
                    "attributes": {
                        "id": "main_col",
                        "type": "Column",
                        "text": "",
                        "bounds": "[0,100][1260,2600]",
                        "clickable": "false",
                        "visible": "true"
                    },
                    "children": [
                        {
                            "attributes": {
                                "id": "title_txt",
                                "type": "Text",
                                "text": "你好 Open-DevEco\nLine2",
                                "bounds": "[48,180][600,240]",
                                "clickable": "false",
                                "visible": "true"
                            },
                            "children": []
                        },
                        {
                            "attributes": {
                                "id": "submit_btn",
                                "type": "Button",
                                "text": "Submit \u4E2D\u6587 \uD83D\uDE00",
                                "bounds": "[48,300][400,380]",
                                "clickable": "true",
                                "visible": "false",
                                "enabled": "true"
                            },
                            "children": []
                        }
                    ]
                }
            ]
        }"#;

        let nodes = parse_uitest_layout_json(json).expect("nested layout should parse");
        assert_eq!(nodes.len(), 4);

        assert_eq!(nodes[0].id, "root_win");
        assert_eq!(nodes[0].widget_type, "root");
        assert_eq!(nodes[0].depth, 0);
        assert!(!nodes[0].clickable);
        assert!(nodes[0].visible);
        // 完整有序 attributes
        let keys: Vec<&str> = nodes[0]
            .attributes
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        let mut sorted = keys.clone();
        sorted.sort();
        assert_eq!(keys, sorted);
        assert!(
            nodes[0]
                .attributes
                .contains(&("hostWindowId".to_owned(), "15".to_owned()))
        );

        assert_eq!(nodes[1].id, "main_col");
        assert_eq!(nodes[1].widget_type, "Column");
        assert_eq!(nodes[1].depth, 1);

        assert_eq!(nodes[2].id, "title_txt");
        assert_eq!(nodes[2].widget_type, "Text");
        assert_eq!(nodes[2].text, "你好 Open-DevEco\nLine2");
        assert_eq!(nodes[2].depth, 2);

        assert_eq!(nodes[3].id, "submit_btn");
        assert_eq!(nodes[3].widget_type, "Button");
        assert_eq!(nodes[3].text, "Submit 中文 😀");
        assert_eq!(nodes[3].bounds, "[48,300][400,380]");
        assert!(nodes[3].clickable);
        assert!(!nodes[3].visible);
        assert_eq!(nodes[3].depth, 2);
        assert!(
            nodes[3]
                .attributes
                .contains(&("enabled".to_owned(), "true".to_owned()))
        );
    }

    #[test]
    fn parses_flat_and_direct_field_uitest_nodes() {
        let json = r#"{
            "id": "page_root",
            "type": "Row",
            "bounds": "[0,0][1080,2400]",
            "clickable": false,
            "visible": true,
            "zIndex": 1,
            "children": [
                {
                    "key": "item_text",
                    "widgetType": "Text",
                    "text": "Flat Item",
                    "origBounds": "[10,10][200,50]",
                    "clickable": true
                }
            ]
        }"#;

        let nodes = parse_uitest_layout_json(json).expect("flat layout should parse");
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].id, "page_root");
        assert_eq!(nodes[0].widget_type, "Row");
        assert_eq!(nodes[0].depth, 0);
        assert!(!nodes[0].clickable);
        assert!(nodes[0].visible);
        assert!(
            nodes[0]
                .attributes
                .contains(&("zIndex".to_owned(), "1".to_owned()))
        );
        assert!(
            !nodes[0]
                .attributes
                .iter()
                .any(|(k, _)| k == "children" || k == "attributes")
        );

        assert_eq!(nodes[1].id, "item_text");
        assert_eq!(nodes[1].widget_type, "Text");
        assert_eq!(nodes[1].text, "Flat Item");
        assert_eq!(nodes[1].bounds, "[10,10][200,50]");
        assert!(nodes[1].clickable);
        assert!(nodes[1].visible);
        assert_eq!(nodes[1].depth, 1);
    }

    #[test]
    fn parses_empty_uitest_trees() {
        assert!(parse_uitest_layout_json("{}").unwrap().is_empty());
        assert!(parse_uitest_layout_json("[]").unwrap().is_empty());
        assert!(
            parse_uitest_layout_json(r#"{"children": []}"#)
                .unwrap()
                .is_empty()
        );
        assert!(
            parse_uitest_layout_json(r#"{"attributes": {}, "children": []}"#)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn rejects_malformed_uitest_json() {
        for bad in [
            "",
            "   ",
            "{invalid",
            r#"{"attributes": "not_object"}"#,
            r#"{"attributes": {"type": "Column"}, "children": "bad"}"#,
            r#"{"attributes": {"type": "Column"}, "children": [123]}"#,
            r#"{"attributes": {"type": "Column"}} trailing"#,
            r#""just a string""#,
            "42",
            r#"{"attributes": {"text": "\uD800"}}"#,
            r#"{"attributes": {"val": 01}}"#,
        ] {
            assert!(
                parse_uitest_layout_json(bad).is_err(),
                "expected error for malformed input: {bad}"
            );
        }
    }

    #[test]
    fn guards_against_excessive_tree_depth_without_stack_overflow() {
        let mut json = String::new();
        let total_levels = MAX_INSPECTOR_DEPTH + 40;
        for i in 0..total_levels {
            json.push_str(&format!(
                r#"{{"attributes":{{"id":"n{i}","type":"Column"}},"children":["#,
            ));
        }
        json.push_str(r#"{"attributes":{"id":"leaf","type":"Text"}}"#);
        for _ in 0..total_levels {
            json.push_str("]}");
        }

        let nodes = parse_uitest_layout_json(&json).expect("deep tree should truncate safely");
        assert_eq!(nodes.len(), MAX_INSPECTOR_DEPTH + 1);
        assert_eq!(nodes.first().unwrap().depth, 0);
        assert_eq!(nodes.last().unwrap().depth, MAX_INSPECTOR_DEPTH);

        let deep_brackets = format!(
            "{}{}",
            "[".repeat(MAX_JSON_DEPTH + 10),
            "]".repeat(MAX_JSON_DEPTH + 10)
        );
        assert!(parse_uitest_layout_json(&deep_brackets).is_err());
    }

    #[test]
    fn parses_faultlog_listing_and_filters_noise() {
        let ls = "\
            total 48\r\n\
            .\r\n\
            ..\r\n\
            jscrash-com.example.demo-20010045-20261216094210\r\n\
            cppcrash-render_service-1003-20261216093005\r\n\
            appfreeze-com.example.demo-20010045-20261216091500\r\n\
            syswarning-foundation-1000-20261216090000\r\n\
            sys_warning-powermgr-1000-20261216085500\r\n\
            /data/log/faultlog/faultlogger/jscrash-com.other-20010099-20261216080000\r\n\
            temp/\r\n\
            faultlogger.conf\r\n\
            ls: /data/log/faultlog/faultlogger/missing: No such file or directory\r\n";

        let parsed = parse_faultlog_listing(ls);
        assert_eq!(
            parsed,
            vec![
                (
                    "jscrash-com.example.demo-20010045-20261216094210".to_owned(),
                    "jscrash".to_owned()
                ),
                (
                    "cppcrash-render_service-1003-20261216093005".to_owned(),
                    "cppcrash".to_owned()
                ),
                (
                    "appfreeze-com.example.demo-20010045-20261216091500".to_owned(),
                    "appfreeze".to_owned()
                ),
                (
                    "syswarning-foundation-1000-20261216090000".to_owned(),
                    "syswarning".to_owned()
                ),
                (
                    "sys_warning-powermgr-1000-20261216085500".to_owned(),
                    "syswarning".to_owned()
                ),
                (
                    "jscrash-com.other-20010099-20261216080000".to_owned(),
                    "jscrash".to_owned()
                ),
            ]
        );
        assert!(parse_faultlog_listing("").is_empty());
        assert!(
            parse_faultlog_listing(
                "ls: /data/log/faultlog/faultlogger: No such file or directory\n"
            )
            .is_empty()
        );
    }

    #[test]
    fn extracts_faultlog_timestamps_and_builds_summaries() {
        assert_eq!(
            extract_faultlog_timestamp("jscrash-com.example.app-20010045-20261216094210"),
            "2026-12-16 09:42:10"
        );
        assert_eq!(
            extract_faultlog_timestamp("cppcrash-demo-1001-20261216094210123"),
            "2026-12-16 09:42:10.123"
        );
        assert_eq!(
            extract_faultlog_timestamp("appfreeze-demo-20261216-091500"),
            "2026-12-16 09:15:00"
        );
        assert_eq!(extract_faultlog_timestamp("jscrash-demo-no-ts"), "");

        let jscrash_content = "\
            Build info:OpenHarmony 5.0.0.1\r\n\
            Timestamp:2026-12-16 09:42:10.123\r\n\
            Module name:com.example.app\r\n\
            Pid:1234\r\n\
            Reason:TypeError\r\n\
            Error name:TypeError\r\n\
            Error message:Cannot read property 'foo' of undefined\r\n\
            Stacktrace:\r\n\
                at onClick (entry/src/main/ets/pages/Index.ets:42:10)\r\n";

        let js_summary = build_faultlog_summary(
            "jscrash-com.example.app-20010045-20261216094210",
            "jscrash",
            jscrash_content,
        );
        assert_eq!(js_summary.kind, "jscrash");
        assert_eq!(js_summary.timestamp, "2026-12-16 09:42:10");
        assert_eq!(
            js_summary.summary,
            "[com.example.app] TypeError: Cannot read property 'foo' of undefined"
        );
        assert!(
            js_summary
                .raw_excerpt
                .contains("at onClick (entry/src/main/ets/pages/Index.ets:42:10)")
        );

        let cpp_content = "\
            Timestamp:2026-12-16 09:30:05.000\n\
            Process name:com.example.native\n\
            Reason:Signal:SIGSEGV(SEGV_MAPERR)@0x00000010\n\
            #00 pc 000000000001a2b4 /data/storage/el1/bundle/libs/arm64/libentry.so\n";
        let cpp_summary = build_faultlog_summary("cppcrash-native-no-ts", "cppcrash", cpp_content);
        assert_eq!(cpp_summary.timestamp, "2026-12-16 09:30:05.000");
        assert_eq!(
            cpp_summary.summary,
            "[com.example.native] Signal:SIGSEGV(SEGV_MAPERR)@0x00000010"
        );
    }
    #[test]
    fn parses_bounds_and_hit_tests_deepest_visible_node() {
        assert_eq!(
            parse_bounds("[0,0][1080,2400]"),
            Some(UiRect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            })
        );
        assert_eq!(parse_bounds("bad"), None);
        let nodes = parse_uitest_layout_json(
            r#"{"attributes":{"id":"root","type":"Column","bounds":"[0,0][1080,2400]"},
                "children":[
                  {"attributes":{"id":"hidden","type":"Button","bounds":"[10,10][50,50]","visible":"false"}},
                  {"attributes":{"id":"btn","type":"Button","bounds":"[10,20][300,80]","visible":"true"}}
                ]}"#,
        )
        .unwrap();
        assert_eq!(hit_test_ui_layout(&nodes, 15, 25), Some(2));
        assert_eq!(hit_test_ui_layout(&nodes, 400, 400), Some(0));
        assert_eq!(hit_test_ui_layout(&nodes, 5000, 5000), None);
    }
}
