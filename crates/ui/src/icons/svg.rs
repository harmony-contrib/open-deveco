//! Sandboxed SVG whitelist sanitizer and multi-color `resvg` raster cache
//! for third-party Zed Icon Theme assets.
use std::{
    collections::HashMap,
    fmt::Write as _,
    sync::{Mutex, OnceLock},
};

use base64::Engine as _;
use nsh_core::element::ImageSrc;

const MAX_SVG_BYTES: usize = 256 * 1024;
const MAX_RASTER_CACHE_ENTRIES: usize = 4096;
const MAX_XML_NODES: u32 = 16_384;

const ALLOWED_ELEMENTS: &[&str] = &[
    "svg",
    "g",
    "defs",
    "symbol",
    "use",
    "path",
    "circle",
    "ellipse",
    "rect",
    "polygon",
    "polyline",
    "line",
    "linearGradient",
    "radialGradient",
    "stop",
    "clipPath",
    "mask",
    "pattern",
    "style",
];

const DRAWABLE_ELEMENTS: &[&str] = &[
    "path", "circle", "ellipse", "rect", "polygon", "polyline", "line", "use",
];

const ALLOWED_ATTRS: &[&str] = &[
    "id",
    "class",
    "width",
    "height",
    "viewBox",
    "preserveAspectRatio",
    "version",
    "transform",
    "gradientTransform",
    "patternTransform",
    "clipPathUnits",
    "maskUnits",
    "maskContentUnits",
    "gradientUnits",
    "spreadMethod",
    "d",
    "x",
    "y",
    "x1",
    "y1",
    "x2",
    "y2",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "fx",
    "fy",
    "points",
    "dx",
    "dy",
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-opacity",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "opacity",
    "stop-color",
    "stop-opacity",
    "offset",
    "color",
    "display",
    "visibility",
    "overflow",
    "clip-rule",
    "clip-path",
    "mask",
    "paint-order",
    "vector-effect",
    "shape-rendering",
    "style",
    "mix-blend-mode",
    "isolation",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SanitizedSvg {
    pub markup: String,
    pub uses_current_color: bool,
    pub stripped_unsafe: bool,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    theme_id: String,
    asset_path: String,
    pixel_size: u32,
    tint_hex: Option<String>,
}

#[derive(Default)]
struct RasterCache {
    entries: HashMap<CacheKey, Option<ImageSrc>>,
    hits: usize,
    misses: usize,
}

fn cache() -> &'static Mutex<RasterCache> {
    static CACHE: OnceLock<Mutex<RasterCache>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

fn valid_fragment_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn sanitize_local_fragment(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let frag = trimmed.strip_prefix('#')?;
    valid_fragment_id(frag).then(|| format!("#{frag}"))
}

fn contains_forbidden_uri_or_script(value: &str) -> bool {
    if value.contains('\\') {
        return true;
    }
    let lower = value.to_ascii_lowercase();
    let compact: String = lower
        .chars()
        .filter(|ch| !ch.is_ascii_whitespace())
        .collect();
    for needle in [
        "javascript:",
        "vbscript:",
        "data:",
        "http://",
        "https://",
        "file://",
        "ftp://",
        "expression(",
        "@import",
        "-moz-binding",
        "behavior:",
    ] {
        if compact.contains(needle) {
            return true;
        }
    }
    false
}

fn check_urls_local_only(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(idx) = rest.find("url(") {
        let after = &rest[idx + 4..];
        let Some(end) = after.find(')') else {
            return false;
        };
        let inner = after[..end].trim().trim_matches(['"', '\'']).trim();
        if !inner.starts_with('#') || !valid_fragment_id(&inner[1..]) {
            return false;
        }
        rest = &after[end + 1..];
    }
    true
}

fn strip_css_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("*/") else {
            return out;
        };
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

fn replace_current_color(input: &str, tint_hex: Option<&str>) -> (String, bool) {
    let lower = input.to_ascii_lowercase();
    let mut found = false;
    let mut search = 0usize;
    let mut out = String::with_capacity(input.len());
    while let Some(rel) = lower[search..].find("currentcolor") {
        let idx = search + rel;
        let end = idx + "currentcolor".len();
        let left_ok = idx == 0
            || !input[..idx]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        let right_ok = end == input.len()
            || !input[end..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if left_ok && right_ok {
            found = true;
            out.push_str(&input[search..idx]);
            out.push_str(tint_hex.unwrap_or(&input[idx..end]));
            search = end;
        } else {
            out.push_str(&input[search..end]);
            search = end;
        }
    }
    if !found {
        return (input.to_owned(), false);
    }
    out.push_str(&input[search..]);
    (out, true)
}

fn sanitize_style_declarations(
    raw: &str,
    tint_hex: Option<&str>,
    uses_current_color: &mut bool,
    stripped_unsafe: &mut bool,
) -> String {
    let no_comments = strip_css_comments(raw);
    let mut out = Vec::new();
    for decl in no_comments.split(';') {
        let trimmed = decl.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((prop, val)) = trimmed.split_once(':') else {
            *stripped_unsafe = true;
            continue;
        };
        let prop = prop.trim();
        let val = val.trim();
        if prop.is_empty()
            || val.is_empty()
            || contains_forbidden_uri_or_script(prop)
            || contains_forbidden_uri_or_script(val)
            || !check_urls_local_only(val)
        {
            *stripped_unsafe = true;
            continue;
        }
        let (replaced, used) = replace_current_color(val, tint_hex);
        *uses_current_color |= used;
        out.push(format!("{prop}:{replaced}"));
    }
    out.join(";")
}

fn sanitize_stylesheet(
    raw: &str,
    tint_hex: Option<&str>,
    uses_current_color: &mut bool,
    stripped_unsafe: &mut bool,
) -> String {
    let no_comments = strip_css_comments(raw);
    let mut out = String::new();
    let mut rest = no_comments.as_str();
    while let Some(open) = rest.find('{') {
        let raw_selector = &rest[..open];
        let selector = if let Some((prefix, tail)) = raw_selector.rsplit_once(';') {
            if !prefix.trim().is_empty() {
                *stripped_unsafe = true;
            }
            tail.trim()
        } else {
            raw_selector.trim()
        };
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('}') else {
            *stripped_unsafe = true;
            break;
        };
        let body = &after_open[..close];
        rest = &after_open[close + 1..];
        if selector.starts_with('@') || contains_forbidden_uri_or_script(selector) {
            *stripped_unsafe = true;
            continue;
        }
        let clean_body =
            sanitize_style_declarations(body, tint_hex, uses_current_color, stripped_unsafe);
        if !selector.is_empty() && !clean_body.is_empty() {
            let _ = write!(out, "{selector}{{{clean_body}}}");
        }
    }
    if !rest.trim().is_empty() {
        *stripped_unsafe = true;
    }
    out
}

fn push_xml_escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
}

fn emit_sanitized_node(
    node: roxmltree::Node<'_, '_>,
    is_root: bool,
    tint_hex: Option<&str>,
    out: &mut String,
    uses_current_color: &mut bool,
    stripped_unsafe: &mut bool,
    has_drawable: &mut bool,
) {
    if !node.is_element() {
        return;
    }
    let tag = node.tag_name().name();
    if !ALLOWED_ELEMENTS.contains(&tag) {
        *stripped_unsafe = true;
        return;
    }
    if DRAWABLE_ELEMENTS.contains(&tag) {
        *has_drawable = true;
    }

    if tag == "style" {
        let raw_css: String = node
            .children()
            .filter_map(|c| c.is_text().then(|| c.text()).flatten())
            .collect();
        let clean_css =
            sanitize_stylesheet(&raw_css, tint_hex, uses_current_color, stripped_unsafe);
        if !clean_css.is_empty() {
            out.push_str("<style>");
            push_xml_escaped(out, &clean_css);
            out.push_str("</style>");
        }
        return;
    }

    let mut attrs: Vec<(String, String)> = Vec::new();
    let mut has_href = false;
    for attr in node.attributes() {
        let name = attr.name();
        if name.eq_ignore_ascii_case("xmlns") || name.to_ascii_lowercase().starts_with("xmlns:") {
            continue;
        }
        if name.to_ascii_lowercase().starts_with("on") {
            *stripped_unsafe = true;
            continue;
        }
        if name == "href" {
            let is_xlink = attr.namespace() == Some("http://www.w3.org/1999/xlink");
            if let Some(clean_frag) = sanitize_local_fragment(attr.value()) {
                attrs.push((
                    if is_xlink {
                        "xlink:href".to_owned()
                    } else {
                        "href".to_owned()
                    },
                    clean_frag,
                ));
                has_href = true;
            } else {
                *stripped_unsafe = true;
            }
            continue;
        }
        if !ALLOWED_ATTRS.contains(&name) {
            *stripped_unsafe = true;
            continue;
        }
        let val = attr.value();
        if contains_forbidden_uri_or_script(val) || !check_urls_local_only(val) {
            *stripped_unsafe = true;
            continue;
        }
        let clean_val = if name == "style" {
            let s = sanitize_style_declarations(val, tint_hex, uses_current_color, stripped_unsafe);
            if s.is_empty() {
                continue;
            }
            s
        } else {
            let (replaced, used) = replace_current_color(val, tint_hex);
            *uses_current_color |= used;
            replaced
        };
        attrs.push((name.to_owned(), clean_val));
    }

    if tag == "use" && !has_href {
        return;
    }

    let mut child_buf = String::new();
    for child in node.children() {
        emit_sanitized_node(
            child,
            false,
            tint_hex,
            &mut child_buf,
            uses_current_color,
            stripped_unsafe,
            has_drawable,
        );
    }

    out.push('<');
    out.push_str(tag);
    if is_root {
        out.push_str(
            r#" xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink""#,
        );
    }
    for (name, val) in attrs {
        out.push(' ');
        out.push_str(&name);
        out.push_str("=\"");
        push_xml_escaped(out, &val);
        out.push('"');
    }
    if child_buf.is_empty() {
        out.push_str("/>");
    } else {
        out.push('>');
        out.push_str(&child_buf);
        out.push_str("</");
        out.push_str(tag);
        out.push('>');
    }
}

/// Sanitize untrusted extension SVG bytes through a strict XML + element/attribute
/// whitelist before passing to `resvg`. Rejects DOCTYPE/entity expansion,
/// non-UTF8/oversized inputs, and SVGs left without drawable geometry.
pub(crate) fn sanitize_svg(raw: &[u8], tint_hex: Option<&str>) -> Result<SanitizedSvg, String> {
    if raw.is_empty() || raw.len() > MAX_SVG_BYTES {
        return Err("SVG asset is empty or exceeds size limit".into());
    }
    let source = std::str::from_utf8(raw).map_err(|_| "SVG asset is not valid UTF-8".to_owned())?;
    let doc = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: MAX_XML_NODES,
            entity_resolver: None,
        },
    )
    .map_err(|e| format!("Invalid SVG XML: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" {
        return Err("SVG root element must be <svg>".into());
    }

    let mut markup = String::with_capacity(source.len().min(MAX_SVG_BYTES));
    let mut uses_current_color = false;
    let mut stripped_unsafe = false;
    let mut has_drawable = false;
    emit_sanitized_node(
        root,
        true,
        tint_hex,
        &mut markup,
        &mut uses_current_color,
        &mut stripped_unsafe,
        &mut has_drawable,
    );
    if !has_drawable {
        return Err("SVG contains no safe drawable geometry".into());
    }
    Ok(SanitizedSvg {
        markup,
        uses_current_color,
        stripped_unsafe,
    })
}

fn rasterize_rgba_pixels(markup: &str, pixel_size: u32) -> Result<(u32, Vec<u8>), String> {
    let size = pixel_size.clamp(8, 256);
    let mut options = resvg::usvg::Options::default();
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    options.image_href_resolver.resolve_data = Box::new(|_, _, _| None);
    let tree = resvg::usvg::Tree::from_str(markup, &options)
        .map_err(|e| format!("Invalid SVG tree: {e}"))?;
    let base = tree.size();
    let (w, h) = (base.width().max(1.0), base.height().max(1.0));
    let scale = (size as f32 / w).min(size as f32 / h);
    let dx = (size as f32 - w * scale) * 0.5;
    let dy = (size as f32 - h * scale) * 0.5;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size)
        .ok_or_else(|| "Failed to allocate SVG pixmap".to_owned())?;
    let transform = resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(dx, dy);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Ok((size, pixmap.take_demultiplied()))
}

fn rasterize_sanitized_svg(markup: &str, pixel_size: u32) -> Result<ImageSrc, String> {
    let (size, pixels) = rasterize_rgba_pixels(markup, pixel_size)?;
    Ok(ImageSrc::rgba(size, size, pixels))
}

fn raster_data_uri(asset_path: &str, raw: &[u8]) -> Result<ImageSrc, String> {
    if raw.is_empty() || raw.len() > MAX_SVG_BYTES {
        return Err("Raster icon exceeds size limit".into());
    }
    let ext = std::path::Path::new(asset_path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" if raw.starts_with(b"\x89PNG\r\n\x1a\n") => "image/png",
        "webp" if raw.len() >= 12 && &raw[..4] == b"RIFF" && &raw[8..12] == b"WEBP" => "image/webp",
        "ico" if raw.starts_with(b"\x00\x00\x01\x00") => "image/x-icon",
        _ => {
            return Err(format!(
                "Unsupported or malformed raster icon: {asset_path}"
            ));
        }
    };
    let encoded = base64::engine::general_purpose::STANDARD.encode(raw);
    Ok(ImageSrc::from(format!("data:{mime};base64,{encoded}")))
}

fn decode_uncached_icon(
    asset_path: &str,
    raw: &[u8],
    pixel_size: u32,
    tint_hex: Option<&str>,
) -> Option<(ImageSrc, bool)> {
    let is_svg = std::path::Path::new(asset_path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"));
    if is_svg {
        let sanitized = sanitize_svg(raw, tint_hex).ok()?;
        let src = rasterize_sanitized_svg(&sanitized.markup, pixel_size).ok()?;
        Some((src, sanitized.uses_current_color))
    } else {
        let src = raster_data_uri(asset_path, raw).ok()?;
        Some((src, false))
    }
}

/// Sanitize, rasterize, and cache an icon theme asset keyed by
/// `(theme_id, asset_path, pixel_size)` (plus foreground tint when the SVG
/// relies on `currentColor`).
pub(crate) fn cached_icon(
    theme_id: &str,
    asset_path: &str,
    raw: &[u8],
    pixel_size: u32,
    tint_hex: &str,
) -> Option<ImageSrc> {
    let neutral_key = CacheKey {
        theme_id: theme_id.to_owned(),
        asset_path: asset_path.to_owned(),
        pixel_size,
        tint_hex: None,
    };
    let tinted_key = CacheKey {
        theme_id: theme_id.to_owned(),
        asset_path: asset_path.to_owned(),
        pixel_size,
        tint_hex: Some(tint_hex.to_owned()),
    };
    {
        let mut guard = cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = guard.entries.get(&neutral_key).cloned() {
            guard.hits += 1;
            return hit;
        }
        if let Some(hit) = guard.entries.get(&tinted_key).cloned() {
            guard.hits += 1;
            return hit;
        }
    }

    let decoded = decode_uncached_icon(asset_path, raw, pixel_size, Some(tint_hex));
    let mut guard = cache().lock().unwrap_or_else(|e| e.into_inner());
    guard.misses += 1;
    if guard.entries.len() >= MAX_RASTER_CACHE_ENTRIES {
        guard.entries.clear();
    }
    match decoded {
        Some((src, true)) => {
            guard.entries.insert(tinted_key, Some(src.clone()));
            Some(src)
        }
        Some((src, false)) => {
            guard.entries.insert(neutral_key, Some(src.clone()));
            Some(src)
        }
        None => {
            guard.entries.insert(neutral_key, None);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizer_strips_xss_ssrf_and_rejects_dtd_entities() {
        let malicious = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" onload="alert(1)">
            <script>fetch('https://evil.test')</script>
            <foreignObject width="16" height="16"><body xmlns="http://www.w3.org/1999/xhtml"/></foreignObject>
            <image href="https://evil.test/ping.png" width="16" height="16"/>
            <use xlink:href="https://evil.test/bad.svg#sym" xmlns:xlink="http://www.w3.org/1999/xlink"/>
            <style>@import url("https://evil.test/x.css"); .a { fill: #f38ba8; background: url(https://evil.test/y.png); }</style>
            <path class="a" d="M2 2h12v12H2z" fill="#89b4fa" onclick="evil()" style="clip-path: url(https://evil.test/c.svg#id); stroke: #a6e3a1"/>
        </svg>"##;
        let sanitized = sanitize_svg(malicious, None).expect("safe geometry remains");
        assert!(sanitized.stripped_unsafe);
        let lower = sanitized.markup.to_ascii_lowercase();
        assert!(!lower.contains("<script"));
        assert!(!lower.contains("foreignobject"));
        assert!(!lower.contains("onload"));
        assert!(!lower.contains("onclick"));
        assert!(!lower.contains("https://"));
        assert!(!lower.contains("@import"));
        assert!(!lower.contains("<image"));
        assert!(sanitized.markup.contains("#89b4fa"));

        let dtd = br#"<!DOCTYPE svg [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><svg xmlns="http://www.w3.org/2000/svg"><text>&xxe;</text></svg>"#;
        assert!(sanitize_svg(dtd, None).is_err());

        let only_script =
            br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#;
        assert!(sanitize_svg(only_script, None).is_err());
    }

    #[test]
    fn resvg_renders_multicolor_svg_and_caches_by_theme_path_and_size() {
        let multi = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
            <rect x="0" y="0" width="8" height="16" fill="#ff3366"/>
            <rect x="8" y="0" width="8" height="16" fill="#22cc88"/>
        </svg>"##;

        let before = {
            let guard = cache().lock().unwrap();
            (guard.hits, guard.misses)
        };
        let first = cached_icon("test.theme", "icons/multi.svg", multi, 32, "#ffffff").unwrap();
        let second = cached_icon("test.theme", "icons/multi.svg", multi, 32, "#ffffff").unwrap();
        assert_eq!(first, second);
        let after = {
            let guard = cache().lock().unwrap();
            (guard.hits, guard.misses)
        };
        assert_eq!(after.0, before.0 + 1);
        assert_eq!(after.1, before.1 + 1);

        assert!(!first.is_empty());
        let sanitized = sanitize_svg(multi, Some("#ffffff")).expect("sanitize multi-color SVG");
        let (width, bytes) =
            rasterize_rgba_pixels(&sanitized.markup, 32).expect("rasterize multi-color SVG");
        assert_eq!(width, 32);
        assert_eq!(bytes.len(), 32 * 32 * 4);
        // Left pixel is red-pink, right pixel is teal-green -> distinct multi-color output.
        let left_px = &bytes[(16 * 32 + 4) * 4..][..4];
        let right_px = &bytes[(16 * 32 + 28) * 4..][..4];
        assert!(left_px[0] > 200 && left_px[2] > 60);
        assert!(right_px[1] > 180 && right_px[0] < 80);
    }
}
