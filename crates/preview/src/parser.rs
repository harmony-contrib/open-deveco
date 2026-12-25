//! ArkTS / ArkUI 声明式语法解析器（支持 `@Entry` / `@Component`、`@State`/`@Prop`/`@Link` 与 `build()` 组件树）。

use std::collections::HashMap;

use open_deveco_core::{PreviewDevice, PreviewDeviceProfile, PreviewNode, PreviewTarget};

/// 解析后的 ArkTS 单组件预览摘要。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedArkUiComponent {
    pub component_name: String,
    pub state_vars: Vec<(String, String)>,
    pub nodes: Vec<PreviewNode>,
}

#[derive(Debug, Clone)]
struct StructCandidate {
    name: String,
    previews: Vec<String>,
    is_entry: bool,
    is_component: bool,
    body_start: usize,
    body_end: usize,
}

/// 解析 ArkTS 源码中的组件名称、状态变量与 `build()` 声明式节点树。
pub fn parse_arkui_source(source: &str, fallback_name: &str) -> ParsedArkUiComponent {
    parse_targets(source, fallback_name).0
}

pub(super) fn parse_targets(
    source: &str,
    fallback_name: &str,
) -> (ParsedArkUiComponent, Vec<PreviewTarget>) {
    let (parsed, targets, _) = parse_components(source, fallback_name);
    (parsed, targets)
}

pub(super) fn parse_components(
    source: &str,
    fallback_name: &str,
) -> (
    ParsedArkUiComponent,
    Vec<PreviewTarget>,
    std::collections::BTreeMap<String, open_deveco_core::PreviewComponentSummary>,
) {
    let structs = find_structs(source);
    let mut targets = Vec::new();
    for st in &structs {
        if st.is_entry {
            targets.insert(
                0,
                PreviewTarget {
                    title: st.name.clone(),
                    card: fallback_name == "WidgetCard",
                    ..Default::default()
                },
            );
        }
        for args in &st.previews {
            targets.push(annotation(&st.name, args));
        }
    }
    if targets.is_empty() {
        targets.push(PreviewTarget {
            title: fallback_name.to_owned(),
            card: fallback_name == "WidgetCard",
            ..Default::default()
        });
    }
    let parse_struct = |st: &StructCandidate| -> ParsedArkUiComponent {
        let body = &source[st.body_start..st.body_end];
        let state_vars = extract_state_vars(body);
        let var_map: HashMap<&str, &str> = state_vars
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let nodes = match find_build_body(body) {
            Some((b_start, b_end)) => parse_build_block(&body[b_start..b_end], 0, &var_map),
            None => Vec::new(),
        };
        ParsedArkUiComponent {
            component_name: st.name.clone(),
            state_vars,
            nodes,
        }
    };
    let mut components = std::collections::BTreeMap::new();
    for st in &structs {
        if st.is_entry || st.is_component || !st.previews.is_empty() {
            let summary = parse_struct(st);
            components.insert(
                st.name.clone(),
                open_deveco_core::PreviewComponentSummary {
                    component_name: summary.component_name,
                    state_vars: summary.state_vars,
                    nodes: summary.nodes,
                },
            );
        }
    }
    let chosen = structs
        .iter()
        .find(|s| s.is_entry)
        .or_else(|| structs.iter().find(|s| s.is_component))
        .or_else(|| structs.first());

    let parsed = match chosen {
        Some(st) => {
            if let Some(comp) = components.get(&st.name) {
                ParsedArkUiComponent {
                    component_name: comp.component_name.clone(),
                    state_vars: comp.state_vars.clone(),
                    nodes: comp.nodes.clone(),
                }
            } else {
                parse_struct(st)
            }
        }
        None => {
            let nodes = match find_build_body(source) {
                Some((b_start, b_end)) => {
                    let empty = HashMap::new();
                    parse_build_block(&source[b_start..b_end], 0, &empty)
                }
                None => Vec::new(),
            };
            let component_name = if fallback_name.trim().is_empty() {
                "Component".to_owned()
            } else {
                fallback_name.to_owned()
            };
            ParsedArkUiComponent {
                component_name,
                state_vars: Vec::new(),
                nodes,
            }
        }
    };
    (parsed, targets, components)
}

struct Scanner<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Scanner<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek_byte(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_char(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn bump_char(&mut self) -> Option<char> {
        let ch = self.peek_char()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn starts_with(&self, pat: &str) -> bool {
        self.src[self.pos..].starts_with(pat)
    }

    fn skip_line_comment(&mut self) {
        if self.starts_with("//") {
            self.pos += 2;
            while let Some(ch) = self.bump_char() {
                if ch == '\n' {
                    break;
                }
            }
        }
    }

    fn skip_block_comment(&mut self) {
        if self.starts_with("/*") {
            self.pos += 2;
            while !self.is_eof() {
                if self.starts_with("*/") {
                    self.pos += 2;
                    break;
                }
                self.bump_char();
            }
        }
    }

    fn skip_ws_and_comments(&mut self) {
        loop {
            let before = self.pos;
            while let Some(ch) = self.peek_char() {
                if ch.is_whitespace() {
                    self.pos += ch.len_utf8();
                } else {
                    break;
                }
            }
            if self.starts_with("//") {
                self.skip_line_comment();
            } else if self.starts_with("/*") {
                self.skip_block_comment();
            }
            if self.pos == before {
                break;
            }
        }
    }

    /// 跳过同一行内的空白与注释，不跨越 `\n`。
    fn skip_inline_ws_and_comments(&mut self) {
        loop {
            let before = self.pos;
            while let Some(ch) = self.peek_char() {
                if ch != '\n' && ch != '\r' && ch.is_whitespace() {
                    self.pos += ch.len_utf8();
                } else {
                    break;
                }
            }
            if self.starts_with("//") {
                self.pos += 2;
                while let Some(b) = self.peek_byte() {
                    if b == b'\n' || b == b'\r' {
                        break;
                    }
                    self.pos += 1;
                }
            } else if self.starts_with("/*") {
                let saved = self.pos;
                self.skip_block_comment();
                if self.src[saved..self.pos].contains('\n') {
                    self.pos = saved;
                    break;
                }
            }
            if self.pos == before {
                break;
            }
        }
    }

    fn skip_string_literal(&mut self) -> bool {
        let Some(quote) = self.peek_byte() else {
            return false;
        };
        if quote != b'\'' && quote != b'"' && quote != b'`' {
            return false;
        }
        self.pos += 1;
        while !self.is_eof() {
            let b = self.bytes[self.pos];
            if b == b'\\' {
                self.pos += 1;
                if !self.is_eof() {
                    self.bump_char();
                }
                continue;
            }
            if quote == b'`' && b == b'$' && self.src[self.pos..].starts_with("${") {
                self.pos += 2;
                let mut inner_depth = 1usize;
                while !self.is_eof() && inner_depth > 0 {
                    let cur = self.bytes[self.pos];
                    if cur == b'\'' || cur == b'"' || cur == b'`' {
                        self.skip_string_literal();
                    } else if cur == b'{' {
                        inner_depth += 1;
                        self.pos += 1;
                    } else if cur == b'}' {
                        inner_depth -= 1;
                        self.pos += 1;
                    } else {
                        self.bump_char();
                    }
                }
                continue;
            }
            self.bump_char();
            if b == quote {
                break;
            }
        }
        true
    }

    fn read_ident(&mut self) -> Option<String> {
        let start = self.pos;
        let first = self.peek_char()?;
        if !is_ident_start(first) {
            return None;
        }
        self.pos += first.len_utf8();
        while let Some(ch) = self.peek_char() {
            if is_ident_continue(ch) {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        Some(self.src[start..self.pos].to_owned())
    }

    /// 读取由 `open`/`close` 配对包裹的范围 `(inner_start, inner_end)`，并推进光标到 `close` 之后。
    fn read_balanced_range(&mut self, open: u8, close: u8) -> Option<(usize, usize)> {
        if self.peek_byte() != Some(open) {
            return None;
        }
        self.pos += 1;
        let inner_start = self.pos;
        let mut depth = 1usize;
        while !self.is_eof() {
            if self.starts_with("//") {
                self.skip_line_comment();
                continue;
            }
            if self.starts_with("/*") {
                self.skip_block_comment();
                continue;
            }
            if self.skip_string_literal() {
                continue;
            }
            let b = self.bytes[self.pos];
            if b == open {
                depth += 1;
                self.pos += 1;
            } else if b == close {
                depth -= 1;
                if depth == 0 {
                    let inner_end = self.pos;
                    self.pos += 1;
                    return Some((inner_start, inner_end));
                }
                self.pos += 1;
            } else {
                self.bump_char();
            }
        }
        None
    }
}

fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_' || ch == '$'
}

fn is_ident_continue(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '$'
}

// ArkTS permits enum literals in decorator parameters. Decode recognized
// tokens without substituting text inside strings or running project code.
fn annotation_data(args: &str) -> serde_json::Value {
    if let Ok(value) = json5::from_str(args) {
        return value;
    }
    let mut scanner = Scanner::new(args);
    let mut normalized = String::new();
    let mut offset = 0;
    while !scanner.is_eof() {
        scanner.skip_ws_and_comments();
        if scanner.skip_string_literal() {
            continue;
        }
        let start = scanner.pos;
        if scanner.read_ident().as_deref() != Some("ColorMode") || scanner.peek_byte() != Some(b'.')
        {
            if start == scanner.pos {
                scanner.bump_char();
            }
            continue;
        }
        scanner.bump_char();
        let color = match scanner.read_ident().as_deref() {
            Some("DARK" | "COLOR_MODE_DARK") => "'dark'",
            Some("LIGHT" | "COLOR_MODE_LIGHT") => "'light'",
            _ => continue,
        };
        normalized.push_str(&args[offset..start]);
        normalized.push_str(color);
        offset = scanner.pos;
    }
    normalized.push_str(&args[offset..]);
    json5::from_str(&normalized).unwrap_or_default()
}

fn annotation(name: &str, args: &str) -> PreviewTarget {
    // Preview parameters are data. Do not evaluate expressions in project source.
    let data = annotation_data(args);
    let string = |key: &str| data[key].as_str().unwrap_or_default();
    let mut profile =
        PreviewDeviceProfile::new(match string("deviceType").to_ascii_lowercase().as_str() {
            "tablet" => PreviewDevice::Tablet,
            "foldable" | "unfolded" => PreviewDevice::Unfolded,
            "folded" => PreviewDevice::Folded,
            "halffold" | "half_fold" => PreviewDevice::HalfFolded,
            "tv" => PreviewDevice::Tv,
            "car" => PreviewDevice::Car,
            "wearable" | "watch" if string("shape") == "rect" || data["isRound"] == false => {
                PreviewDevice::SquareWearable
            }
            "2in1" | "pc" => PreviewDevice::TwoInOne,
            "wearable" | "watch" => PreviewDevice::Wearable,
            _ => PreviewDevice::Phone,
        });
    for (key, out, min, max) in [
        ("width", &mut profile.width, 20, 3000),
        ("height", &mut profile.height, 20, 3000),
        ("dpi", &mut profile.dpi, 120, 640),
    ] {
        if let Some(n) = data[key].as_u64().filter(|v| (min..=max).contains(v)) {
            *out = n as u32;
        }
    }
    profile.landscape = profile.width > profile.height;
    if !string("locale").is_empty() {
        profile.locale = string("locale").replace('-', "_");
    }
    if !data["colorMode"].is_null() {
        profile.dark = string("colorMode").eq_ignore_ascii_case("dark")
            || data["colorMode"].as_i64() == Some(0);
    }
    PreviewTarget {
        title: data["title"].as_str().unwrap_or(name).to_owned(),
        component: Some(name.to_owned()),
        profile,
        card: false,
    }
}

fn find_structs(source: &str) -> Vec<StructCandidate> {
    let mut sc = Scanner::new(source);
    let mut out = Vec::new();
    let mut previews = Vec::new();
    let mut decorators: Vec<String> = Vec::new();

    while !sc.is_eof() {
        sc.skip_ws_and_comments();
        if sc.is_eof() {
            break;
        }
        if sc.skip_string_literal() {
            decorators.clear();
            previews.clear();
            continue;
        }
        let Some(b) = sc.peek_byte() else {
            break;
        };
        if b == b'@' {
            sc.pos += 1;
            if let Some(dec) = sc.read_ident() {
                sc.skip_ws_and_comments();
                let args = if sc.peek_byte() == Some(b'(') {
                    sc.read_balanced_range(b'(', b')')
                } else {
                    None
                };
                if dec == "Preview" {
                    previews.push(
                        args.map(|(a, b)| source[a..b].to_owned())
                            .unwrap_or_default(),
                    );
                }
                decorators.push(dec);
            }
            continue;
        }
        if b == b'{' {
            let _ = sc.read_balanced_range(b'{', b'}');
            decorators.clear();
            previews.clear();
            continue;
        }
        if b == b'(' {
            let _ = sc.read_balanced_range(b'(', b')');
            continue;
        }
        if let Some(ident) = sc.read_ident() {
            if ident == "export" || ident == "default" {
                continue;
            }
            if ident == "struct" {
                sc.skip_ws_and_comments();
                if let Some(name) = sc.read_ident() {
                    sc.skip_ws_and_comments();
                    // 跳过可能存在的泛型或 implements 子句直到 `{`
                    while !sc.is_eof() && sc.peek_byte() != Some(b'{') {
                        if sc.starts_with("//") {
                            sc.skip_line_comment();
                        } else if sc.starts_with("/*") {
                            sc.skip_block_comment();
                        } else if sc.skip_string_literal() {
                            continue;
                        } else if sc.peek_byte() == Some(b';') {
                            break;
                        } else {
                            sc.bump_char();
                        }
                    }
                    if let Some((body_start, body_end)) = sc.read_balanced_range(b'{', b'}') {
                        let is_entry = decorators.iter().any(|d| d == "Entry");
                        let is_component = decorators
                            .iter()
                            .any(|d| d == "Component" || d == "ComponentV2" || d == "Preview");
                        out.push(StructCandidate {
                            name,
                            previews: std::mem::take(&mut previews),
                            is_entry,
                            is_component,
                            body_start,
                            body_end,
                        });
                    }
                }
                decorators.clear();
                previews.clear();
                continue;
            }
            // 其他顶层语句，清除装饰器
            decorators.clear();
            previews.clear();
            continue;
        }
        sc.bump_char();
        if b == b';' {
            decorators.clear();
            previews.clear();
        }
    }

    out
}

fn is_state_decorator(name: &str) -> bool {
    matches!(
        name,
        "State"
            | "Prop"
            | "Link"
            | "Provide"
            | "Consume"
            | "ObjectLink"
            | "Local"
            | "Param"
            | "Provider"
            | "Consumer"
            | "Computed"
            | "StorageLink"
            | "StorageProp"
            | "LocalStorageLink"
            | "LocalStorageProp"
    )
}

fn extract_state_vars(struct_body: &str) -> Vec<(String, String)> {
    let mut sc = Scanner::new(struct_body);
    let mut vars = Vec::new();
    let mut decorators: Vec<String> = Vec::new();

    while !sc.is_eof() {
        sc.skip_ws_and_comments();
        if sc.is_eof() {
            break;
        }
        if sc.skip_string_literal() {
            decorators.clear();
            continue;
        }
        let Some(b) = sc.peek_byte() else {
            break;
        };
        if b == b'@' {
            sc.pos += 1;
            if let Some(dec) = sc.read_ident() {
                decorators.push(dec);
                sc.skip_ws_and_comments();
                if sc.peek_byte() == Some(b'(') {
                    let _ = sc.read_balanced_range(b'(', b')');
                }
            }
            continue;
        }
        if b == b'{' {
            let _ = sc.read_balanced_range(b'{', b'}');
            decorators.clear();
            continue;
        }
        if b == b'(' {
            let _ = sc.read_balanced_range(b'(', b')');
            continue;
        }
        if b == b';' {
            sc.pos += 1;
            decorators.clear();
            continue;
        }

        if let Some(ident) = sc.read_ident() {
            if matches!(
                ident.as_str(),
                "private" | "public" | "protected" | "readonly" | "static"
            ) {
                continue;
            }

            let has_state = decorators.iter().any(|d| is_state_decorator(d));
            if !has_state {
                decorators.clear();
                // 如果是普通成员或方法，跳过方法体/语句
                skip_member_tail(&mut sc);
                continue;
            }

            let computed = decorators.iter().any(|d| d == "Computed");
            decorators.clear();
            sc.skip_inline_ws_and_comments();
            if computed && ident == "get" {
                if let Some(name) = sc.read_ident() {
                    vars.push((name, String::new()));
                }
                skip_member_tail(&mut sc);
                continue;
            }
            if sc.peek_byte() == Some(b'(') {
                // 装饰的方法（如 @Builder method() {}），非状态变量
                skip_member_tail(&mut sc);
                continue;
            }

            if matches!(sc.peek_byte(), Some(b'?') | Some(b'!')) {
                sc.pos += 1;
                sc.skip_inline_ws_and_comments();
            }

            // 跳过可选类型注解 `: Type`
            if sc.peek_byte() == Some(b':') {
                sc.pos += 1;
                skip_type_annotation(&mut sc);
            }

            sc.skip_inline_ws_and_comments();
            let init_val =
                if sc.peek_byte() == Some(b'=') && !sc.starts_with("=>") && !sc.starts_with("==") {
                    sc.pos += 1;
                    read_initializer_expr(&mut sc)
                } else {
                    if sc.peek_byte() == Some(b';') {
                        sc.pos += 1;
                    }
                    String::new()
                };

            vars.push((ident, init_val));
            continue;
        }

        sc.bump_char();
    }

    vars
}

fn skip_member_tail(sc: &mut Scanner<'_>) {
    let mut paren = 0usize;
    let mut bracket = 0usize;
    while !sc.is_eof() {
        if sc.starts_with("//") {
            sc.skip_line_comment();
            continue;
        }
        if sc.starts_with("/*") {
            sc.skip_block_comment();
            continue;
        }
        if sc.skip_string_literal() {
            continue;
        }
        let Some(b) = sc.peek_byte() else {
            break;
        };
        match b {
            b'(' => {
                paren += 1;
                sc.pos += 1;
            }
            b')' => {
                paren = paren.saturating_sub(1);
                sc.pos += 1;
            }
            b'[' => {
                bracket += 1;
                sc.pos += 1;
            }
            b']' => {
                bracket = bracket.saturating_sub(1);
                sc.pos += 1;
            }
            b'{' => {
                let _ = sc.read_balanced_range(b'{', b'}');
                if paren == 0 && bracket == 0 {
                    break;
                }
            }
            b';' if paren == 0 && bracket == 0 => {
                sc.pos += 1;
                break;
            }
            b'\n' if paren == 0 && bracket == 0 => {
                sc.pos += 1;
                break;
            }
            _ => {
                sc.bump_char();
            }
        }
    }
}

fn skip_type_annotation(sc: &mut Scanner<'_>) {
    let mut paren = 0usize;
    let mut brace = 0usize;
    let mut bracket = 0usize;
    let mut angle = 0usize;

    while !sc.is_eof() {
        if sc.starts_with("//") {
            sc.skip_line_comment();
            continue;
        }
        if sc.starts_with("/*") {
            sc.skip_block_comment();
            continue;
        }
        if sc.skip_string_literal() {
            continue;
        }
        let Some(b) = sc.peek_byte() else {
            break;
        };
        let balanced = paren == 0 && brace == 0 && bracket == 0 && angle == 0;
        if balanced && b == b'=' && !sc.starts_with("=>") && !sc.starts_with("==") {
            break;
        }
        if balanced && b == b';' {
            break;
        }
        if balanced && (b == b'\n' || b == b'\r') {
            let saved = sc.pos;
            sc.skip_ws_and_comments();
            if sc.peek_byte() == Some(b'=') && !sc.starts_with("=>") && !sc.starts_with("==") {
                break;
            }
            sc.pos = saved;
            break;
        }
        match b {
            b'(' => {
                paren += 1;
                sc.pos += 1;
            }
            b')' => {
                paren = paren.saturating_sub(1);
                sc.pos += 1;
            }
            b'{' => {
                brace += 1;
                sc.pos += 1;
            }
            b'}' => {
                brace = brace.saturating_sub(1);
                sc.pos += 1;
            }
            b'[' => {
                bracket += 1;
                sc.pos += 1;
            }
            b']' => {
                bracket = bracket.saturating_sub(1);
                sc.pos += 1;
            }
            b'<' => {
                angle += 1;
                sc.pos += 1;
            }
            b'>' => {
                let prev = sc.pos.checked_sub(1).and_then(|i| sc.bytes.get(i).copied());
                if prev != Some(b'=') {
                    angle = angle.saturating_sub(1);
                }
                sc.pos += 1;
            }
            _ => {
                sc.bump_char();
            }
        }
    }
}

fn read_initializer_expr(sc: &mut Scanner<'_>) -> String {
    sc.skip_inline_ws_and_comments();
    let start = sc.pos;
    let mut end = start;
    let mut paren = 0usize;
    let mut brace = 0usize;
    let mut bracket = 0usize;

    while !sc.is_eof() {
        if sc.starts_with("//") {
            sc.skip_line_comment();
            if paren == 0 && brace == 0 && bracket == 0 {
                break;
            }
            continue;
        }
        if sc.starts_with("/*") {
            sc.skip_block_comment();
            continue;
        }
        if sc.skip_string_literal() {
            end = sc.pos;
            continue;
        }
        let Some(b) = sc.peek_byte() else {
            break;
        };
        let balanced = paren == 0 && brace == 0 && bracket == 0;
        if balanced && b == b';' {
            sc.pos += 1;
            break;
        }
        if balanced && (b == b'\n' || b == b'\r') {
            break;
        }
        match b {
            b'(' => {
                paren += 1;
                sc.pos += 1;
                end = sc.pos;
            }
            b')' => {
                paren = paren.saturating_sub(1);
                sc.pos += 1;
                end = sc.pos;
            }
            b'{' => {
                brace += 1;
                sc.pos += 1;
                end = sc.pos;
            }
            b'}' => {
                brace = brace.saturating_sub(1);
                sc.pos += 1;
                end = sc.pos;
            }
            b'[' => {
                bracket += 1;
                sc.pos += 1;
                end = sc.pos;
            }
            b']' => {
                bracket = bracket.saturating_sub(1);
                sc.pos += 1;
                end = sc.pos;
            }
            _ => {
                sc.bump_char();
                if !b.is_ascii_whitespace() {
                    end = sc.pos;
                }
            }
        }
    }

    normalize_whitespace(sc.src[start..end].trim())
}

fn find_build_body(scope: &str) -> Option<(usize, usize)> {
    let mut sc = Scanner::new(scope);
    while !sc.is_eof() {
        sc.skip_ws_and_comments();
        if sc.is_eof() {
            break;
        }
        if sc.skip_string_literal() {
            continue;
        }
        let Some(b) = sc.peek_byte() else {
            break;
        };
        if b == b'{' {
            let _ = sc.read_balanced_range(b'{', b'}');
            continue;
        }
        if b == b'(' {
            let _ = sc.read_balanced_range(b'(', b')');
            continue;
        }
        if let Some(ident) = sc.read_ident() {
            if ident == "build" {
                sc.skip_ws_and_comments();
                if sc.peek_byte() == Some(b'(') {
                    let _ = sc.read_balanced_range(b'(', b')');
                    sc.skip_ws_and_comments();
                    if sc.peek_byte() == Some(b':') {
                        sc.pos += 1;
                        while !sc.is_eof() && sc.peek_byte() != Some(b'{') {
                            if sc.peek_byte() == Some(b';') {
                                break;
                            }
                            sc.bump_char();
                        }
                    }
                    sc.skip_ws_and_comments();
                    if let Some((start, end)) = sc.read_balanced_range(b'{', b'}') {
                        return Some((start, end));
                    }
                }
            }
            continue;
        }
        sc.bump_char();
    }
    None
}

fn parse_build_block(
    block: &str,
    depth: usize,
    state_vars: &HashMap<&str, &str>,
) -> Vec<PreviewNode> {
    let mut sc = Scanner::new(block);
    let mut nodes = Vec::new();
    let mut prev_keyword = String::new();

    while !sc.is_eof() {
        sc.skip_ws_and_comments();
        if sc.is_eof() {
            break;
        }
        if sc.skip_string_literal() {
            prev_keyword.clear();
            continue;
        }
        let Some(b) = sc.peek_byte() else {
            break;
        };

        if b == b'{' {
            if let Some((cs, ce)) = sc.read_balanced_range(b'{', b'}') {
                nodes.extend(parse_build_block(&block[cs..ce], depth + 1, state_vars));
            }
            prev_keyword.clear();
            continue;
        }

        if b == b'(' {
            let _ = sc.read_balanced_range(b'(', b')');
            prev_keyword.clear();
            continue;
        }

        if b == b';' {
            sc.pos += 1;
            prev_keyword.clear();
            continue;
        }

        if let Some(ident) = sc.read_ident() {
            if ident == "new" {
                prev_keyword = ident;
                continue;
            }

            if matches!(ident.as_str(), "if" | "else") {
                sc.skip_ws_and_comments();
                if ident == "else" && sc.src[sc.pos..].starts_with("if") {
                    // 交由下一轮读取 `if`
                    continue;
                }
                if sc.peek_byte() == Some(b'(') {
                    let _ = sc.read_balanced_range(b'(', b')');
                    sc.skip_ws_and_comments();
                }
                if let Some((cs, ce)) = sc.read_balanced_range(b'{', b'}') {
                    nodes.extend(parse_build_block(&block[cs..ce], depth, state_vars));
                }
                prev_keyword.clear();
                continue;
            }

            if matches!(ident.as_str(), "ForEach" | "LazyForEach") {
                sc.skip_ws_and_comments();
                if let Some((as_start, as_end)) = sc.read_balanced_range(b'(', b')') {
                    extract_foreach_children(
                        &block[as_start..as_end],
                        depth,
                        state_vars,
                        &mut nodes,
                    );
                }
                prev_keyword.clear();
                continue;
            }

            if matches!(ident.as_str(), "let" | "const" | "var" | "return") {
                skip_member_tail(&mut sc);
                prev_keyword.clear();
                continue;
            }

            if prev_keyword != "new" && is_component_candidate(&ident) {
                sc.skip_ws_and_comments();
                let next_byte = sc.peek_byte();
                if next_byte == Some(b'(') || next_byte == Some(b'{') {
                    let raw_args = if next_byte == Some(b'(') {
                        sc.read_balanced_range(b'(', b')')
                            .map(|(s, e)| block[s..e].trim())
                            .unwrap_or("")
                    } else {
                        ""
                    };
                    let label = format_component_label(raw_args, state_vars);
                    let node_idx = nodes.len();
                    nodes.push(PreviewNode {
                        kind: ident,
                        label,
                        depth,
                        props: Vec::new(),
                    });

                    sc.skip_ws_and_comments();
                    if sc.peek_byte() == Some(b'{')
                        && let Some((cs, ce)) = sc.read_balanced_range(b'{', b'}')
                    {
                        let children = parse_build_block(&block[cs..ce], depth + 1, state_vars);
                        nodes.extend(children);
                    }

                    let props = parse_chained_modifiers(&mut sc, block);
                    nodes[node_idx].props = props;
                    prev_keyword.clear();
                    continue;
                }
            }

            // 跳过 `.method(...)` 等普通属性访问链，防止后续 `.Text(...)` 误判
            sc.skip_ws_and_comments();
            while sc.peek_byte() == Some(b'.') {
                sc.pos += 1;
                sc.skip_ws_and_comments();
                let _ = sc.read_ident();
                sc.skip_ws_and_comments();
                if sc.peek_byte() == Some(b'(') {
                    let _ = sc.read_balanced_range(b'(', b')');
                    sc.skip_ws_and_comments();
                }
            }
            prev_keyword.clear();
            continue;
        }

        sc.bump_char();
        prev_keyword.clear();
    }

    nodes
}

fn extract_foreach_children(
    args_src: &str,
    depth: usize,
    state_vars: &HashMap<&str, &str>,
    out: &mut Vec<PreviewNode>,
) {
    let mut sc = Scanner::new(args_src);
    while !sc.is_eof() {
        sc.skip_ws_and_comments();
        if sc.is_eof() {
            break;
        }
        if sc.skip_string_literal() {
            continue;
        }
        if sc.peek_byte() == Some(b'{') {
            if let Some((cs, ce)) = sc.read_balanced_range(b'{', b'}') {
                out.extend(parse_build_block(&args_src[cs..ce], depth, state_vars));
            }
            continue;
        }
        sc.bump_char();
    }
}

fn parse_chained_modifiers(sc: &mut Scanner<'_>, block: &str) -> Vec<(String, String)> {
    let mut props = Vec::new();
    loop {
        let saved = sc.pos;
        sc.skip_ws_and_comments();
        if sc.peek_byte() != Some(b'.') {
            sc.pos = saved;
            break;
        }
        sc.pos += 1;
        sc.skip_ws_and_comments();
        let Some(prop_name) = sc.read_ident() else {
            sc.pos = saved;
            break;
        };
        sc.skip_ws_and_comments();
        if sc.peek_byte() == Some(b'(') {
            let val = sc
                .read_balanced_range(b'(', b')')
                .map(|(s, e)| clean_prop_value(block[s..e].trim()))
                .unwrap_or_default();
            props.push((prop_name, val));
        } else {
            props.push((prop_name, String::new()));
        }
    }
    props
}

fn is_component_candidate(ident: &str) -> bool {
    if is_known_arkui_component(ident) {
        return true;
    }
    let Some(first) = ident.chars().next() else {
        return false;
    };
    if !first.is_ascii_uppercase() {
        return false;
    }
    !matches!(
        ident,
        "String"
            | "Number"
            | "Boolean"
            | "Array"
            | "Object"
            | "Function"
            | "Symbol"
            | "BigInt"
            | "Date"
            | "RegExp"
            | "Error"
            | "Map"
            | "Set"
            | "WeakMap"
            | "WeakSet"
            | "Promise"
            | "Proxy"
            | "Reflect"
            | "Math"
            | "JSON"
            | "ArrayBuffer"
            | "DataView"
            | "Int8Array"
            | "Uint8Array"
            | "Int16Array"
            | "Uint16Array"
            | "Int32Array"
            | "Uint32Array"
            | "Float32Array"
            | "Float64Array"
            | "ForEach"
            | "LazyForEach"
    )
}

fn is_known_arkui_component(ident: &str) -> bool {
    matches!(
        ident,
        "Column"
            | "Row"
            | "Stack"
            | "Flex"
            | "List"
            | "ListItem"
            | "ListItemGroup"
            | "Scroll"
            | "Grid"
            | "GridItem"
            | "GridRow"
            | "GridCol"
            | "Swiper"
            | "Tabs"
            | "TabContent"
            | "Navigation"
            | "NavDestination"
            | "RelativeContainer"
            | "Refresh"
            | "WaterFlow"
            | "FlowItem"
            | "SideBarContainer"
            | "Badge"
            | "Panel"
            | "Stepper"
            | "StepperItem"
            | "Text"
            | "Span"
            | "ImageSpan"
            | "SymbolGlyph"
            | "SymbolSpan"
            | "Button"
            | "Image"
            | "TextInput"
            | "TextArea"
            | "Search"
            | "Toggle"
            | "Progress"
            | "LoadingProgress"
            | "Divider"
            | "Blank"
            | "Slider"
            | "Checkbox"
            | "CheckboxGroup"
            | "Radio"
            | "Rating"
            | "Select"
            | "DatePicker"
            | "TimePicker"
            | "TextPicker"
            | "Counter"
            | "QRCode"
            | "RichText"
            | "Web"
            | "Canvas"
            | "XComponent"
            | "Marquee"
            | "AlphabetIndexer"
            | "Gauge"
            | "DataPanel"
            | "Video"
            | "Hyperlink"
            | "PatternLock"
            | "Menu"
            | "MenuItem"
            | "Rect"
            | "Circle"
            | "Ellipse"
            | "Line"
            | "Polyline"
            | "Polygon"
            | "Path"
            | "Shape"
    )
}

fn format_component_label(raw_args: &str, state_vars: &HashMap<&str, &str>) -> String {
    let trimmed = normalize_whitespace(raw_args.trim());
    if trimmed.is_empty() {
        return String::new();
    }

    // 处理诸如 Button('Click', { stateEffect: true }) 的首个字面量参数
    if let Some(first_arg) = split_first_top_level_arg(&trimmed) {
        if let Some(unquoted) = unquote_simple_string(first_arg) {
            return unquoted;
        }
        if let Some(resolved) = resolve_state_ref(first_arg, state_vars) {
            return resolved;
        }
    }

    if let Some(unquoted) = unquote_simple_string(&trimmed) {
        return unquoted;
    }
    if let Some(resolved) = resolve_state_ref(&trimmed, state_vars) {
        return resolved;
    }

    trimmed
}

fn resolve_state_ref(expr: &str, state_vars: &HashMap<&str, &str>) -> Option<String> {
    let var_name = expr.trim().strip_prefix("this.")?;
    if !var_name.chars().all(is_ident_continue) || var_name.is_empty() {
        return None;
    }
    let val = state_vars.get(var_name)?;
    if val.is_empty() {
        return None;
    }
    Some(unquote_simple_string(val).unwrap_or_else(|| (*val).to_owned()))
}

fn split_first_top_level_arg(args: &str) -> Option<&str> {
    let mut sc = Scanner::new(args);
    let mut paren = 0usize;
    let mut brace = 0usize;
    let mut bracket = 0usize;

    while !sc.is_eof() {
        if sc.skip_string_literal() {
            continue;
        }
        let Some(b) = sc.peek_byte() else {
            break;
        };
        match b {
            b'(' => {
                paren += 1;
                sc.pos += 1;
            }
            b')' => {
                paren = paren.saturating_sub(1);
                sc.pos += 1;
            }
            b'{' => {
                brace += 1;
                sc.pos += 1;
            }
            b'}' => {
                brace = brace.saturating_sub(1);
                sc.pos += 1;
            }
            b'[' => {
                bracket += 1;
                sc.pos += 1;
            }
            b']' => {
                bracket = bracket.saturating_sub(1);
                sc.pos += 1;
            }
            b',' if paren == 0 && brace == 0 && bracket == 0 => {
                return Some(args[..sc.pos].trim());
            }
            _ => {
                sc.bump_char();
            }
        }
    }
    None
}

fn clean_prop_value(raw: &str) -> String {
    let normalized = normalize_whitespace(raw.trim());
    unquote_simple_string(&normalized).unwrap_or(normalized)
}

fn unquote_simple_string(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() < 2 {
        return None;
    }
    let first = trimmed.as_bytes()[0];
    let last = trimmed.as_bytes()[trimmed.len() - 1];
    if (first == b'\'' || first == b'"') && first == last {
        // 确认外层引号从头到尾属于同一字符串字面量（防止 `'a' + 'b'` 被误拆）
        let mut sc = Scanner::new(trimmed);
        if sc.skip_string_literal() && sc.pos == trimmed.len() {
            return Some(trimmed[1..trimmed.len() - 1].to_owned());
        }
    }
    None
}

fn normalize_whitespace(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = false;
    let mut in_quote: Option<u8> = None;
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            if b == b'\\' && i + 1 < bytes.len() {
                i += 1;
                let esc = input[i..].chars().next().unwrap();
                out.push(esc);
                i += esc.len_utf8();
                continue;
            }
            if b == q {
                in_quote = None;
            }
            i += ch.len_utf8();
            prev_space = false;
            continue;
        }

        if b == b'\'' || b == b'"' || b == b'`' {
            in_quote = Some(b);
            out.push(b as char);
            i += 1;
            prev_space = false;
            continue;
        }

        let ch = input[i..].chars().next().unwrap();
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
        i += ch.len_utf8();
    }

    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn v2_state_and_storage_include_computed_getters_without_evaluation() {
        let vars = extract_state_vars(
            r#"
            @Provider() first: number = 1;
            @Consumer('x') value: number = 0;
            @Computed get total(): number { return this.first + this.value; }
            @StorageLink('title') title: string = 'hello';
        "#,
        );
        assert_eq!(
            vars.iter().map(|v| v.0.as_str()).collect::<Vec<_>>(),
            ["first", "value", "total", "title"]
        );
        assert!(vars[2].1.is_empty());
    }

    #[test]
    fn separates_pages_and_decorated_components() {
        let (_, targets) = parse_targets(
            r#"
            // @Preview struct Fake {}
            const sample = '@Preview';
            @Preview({title:'ColorMode.DARK',deviceType:'tablet',
                width:720,height:440,locale:'en-US',colorMode:ColorMode.DARK})
            @Preview({title:'Portrait',width:400,height:820,colorMode:1})
            @ComponentV2 struct Card { build() { Text('Hi') } }
            @Entry @Component struct Page { build() { Card() } }
        "#,
            "Index",
        );
        assert_eq!(targets.len(), 3);
        assert_eq!(targets[0].title, "Page");
        assert_eq!(targets[0].component, None);
        assert_eq!(targets[1].title, "ColorMode.DARK");
        assert_eq!(targets[1].component.as_deref(), Some("Card"));
        let p = &targets[1].profile;
        assert_eq!(p.device, PreviewDevice::Tablet);
        assert_eq!((p.width, p.height), (720, 440));
        assert_eq!(p.locale, "en_US");
        assert!(p.dark && p.landscape);
        assert!(!targets[2].profile.dark);
        assert!(!targets[2].profile.landscape);
        assert!(parse_targets("@Entry @Component struct Tile {}", "WidgetCard").1[0].card);
    }
}
