//! Shared OHPM README preview for the package details dialog and the docked
//! OHPM Index panel. Markdown stays native, links open only validated web
//! URLs, and remote images are limited to the origin that served the README.
use std::collections::HashMap;
use std::sync::LazyLock;

use markdown::{ParseOptions, mdast::Node, to_mdast};
use nsh_base::text_view::{
    Image, TextViewCodeAction, TextViewImageContext, TextViewLinkPressEvent, text_view,
};
use nsh_base::theme;
use nsh_core::{LineHeight, prelude::*};
use regex::Regex;

use crate::controls::{icon_button, lucide_icon, secondary_button, spinner_icon};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::store::ohpm_detail::ReadmeState;

static HTML_IMAGE_SRC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)<img\b[^>]*\bsrc\s*=\s*(?:"([^"]*)"|'([^']*)')"#)
        .expect("OHPM README HTML image pattern")
});

/// Only absolute web links from package metadata may be opened in a browser.
pub(crate) fn classify_link(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return None;
    }
    nsh_core::open_url::check_url(raw).ok()?;
    Some(raw.to_owned())
}

pub(crate) fn open_link(raw: &str) {
    if let Some(url) = classify_link(raw) {
        drop(nsh_core::element::open_url(url));
    }
}

fn open_link_event(event: &TextViewLinkPressEvent) {
    open_link(event.url.as_ref());
}

fn web_origin(raw: &str) -> Option<(String, String, u16)> {
    let url = raw.trim();
    if url.is_empty()
        || url.len() > 2048
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "https" => 443,
        "http" => 80,
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return None;
    }
    let (host, port) = if let Some(after) = authority.strip_prefix('[') {
        let (host, rest) = after.split_once(']')?;
        if host.is_empty() {
            return None;
        }
        let port = if rest.is_empty() {
            default_port
        } else {
            let port = rest.strip_prefix(':')?;
            if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            port.parse::<u16>().ok()?
        };
        (format!("[{host}]"), port)
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        if host.is_empty() || port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        (host.to_ascii_lowercase(), port.parse::<u16>().ok()?)
    } else {
        (authority.to_ascii_lowercase(), default_port)
    };
    Some((scheme, host, port))
}

fn loopback_host(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// A README may load an image only from the origin that served the README.
/// Relative paths, data URLs, plaintext remote hosts and other origins are
/// rendered as restricted placeholders instead of triggering network loads.
pub(crate) fn image_allowed(src: &str, source_url: Option<&str>) -> bool {
    let Some(base) = source_url.and_then(web_origin) else {
        return false;
    };
    let Some(origin) = web_origin(src) else {
        return false;
    };
    if origin.0 == "http" && !loopback_host(&origin.1) {
        return false;
    }
    if base.0 == "http" && !loopback_host(&base.1) {
        return false;
    }
    origin == base
}

fn collect_definitions(node: &Node, definitions: &mut HashMap<String, String>) {
    if let Node::Definition(definition) = node {
        definitions.insert(definition.identifier.clone(), definition.url.clone());
    }
    if let Some(children) = node.children() {
        for child in children {
            collect_definitions(child, definitions);
        }
    }
}

fn collect_images(node: &Node, definitions: &HashMap<String, String>, out: &mut Vec<String>) {
    match node {
        Node::Image(image) => out.push(image.url.clone()),
        Node::ImageReference(reference) => {
            out.push(
                definitions
                    .get(&reference.identifier)
                    .cloned()
                    .unwrap_or_default(),
            );
        }
        Node::Html(html) => {
            for captures in HTML_IMAGE_SRC.captures_iter(&html.value) {
                if let Some(src) = captures.get(1).or_else(|| captures.get(2)) {
                    out.push(src.as_str().to_owned());
                }
            }
        }
        _ => {}
    }
    if let Some(children) = node.children() {
        for child in children {
            collect_images(child, definitions, out);
        }
    }
}

fn image_sources(markdown: &str) -> Vec<String> {
    let Ok(root) = to_mdast(markdown, &ParseOptions::gfm()) else {
        let mut sources = Vec::new();
        if markdown.contains("![") {
            sources.push(String::new());
        }
        sources.extend(
            HTML_IMAGE_SRC
                .captures_iter(markdown)
                .filter_map(|captures| {
                    captures
                        .get(1)
                        .or_else(|| captures.get(2))
                        .map(|src| src.as_str().to_owned())
                }),
        );
        return sources;
    };
    let mut definitions = HashMap::new();
    collect_definitions(&root, &mut definitions);
    let mut sources = Vec::new();
    collect_images(&root, &definitions, &mut sources);
    if sources.is_empty() && markdown.contains("![") {
        sources.push(String::new());
    }
    sources
}

/// Whether the README references images that the source policy will hide.
pub(crate) fn has_restricted_images(markdown: &str, source_url: Option<&str>) -> bool {
    image_sources(markdown)
        .iter()
        .any(|src| !image_allowed(src, source_url))
}

fn image_view(prefix: &'static str, image_node: &Image, source_url: Option<&str>) -> AnyElement {
    let alt = image_node.alt.trim();
    let alt = if alt.is_empty() {
        image_node.src.clone()
    } else {
        alt.to_owned()
    };
    if image_allowed(&image_node.src, source_url) {
        let src = image_node.src.clone();
        return view()
            .test_id(&format!("{prefix}.image"))
            .max_w(relative(1.))
            .rounded(px(6.))
            .overflow_hidden()
            .child(
                image(nsh_core::element::ImageSrc::from(src))
                    .max_w(relative(1.))
                    .max_h(px(260.))
                    .object_fit(nsh_core::ResizeMode::Contain)
                    .label(SharedString::from(alt)),
            )
            .into_element();
    }
    view()
        .test_id(&format!("{prefix}.image.restricted"))
        .max_w(relative(1.))
        .flex_row()
        .items_center()
        .gap_1p5()
        .px_2()
        .py_1()
        .rounded(px(4.))
        .bg(move || theme().muted)
        .border_1()
        .border_color(move || theme().border)
        .child(lucide_icon(Lucide::FileImage, 13., move || {
            color(theme().muted_foreground)
        }))
        .child(
            text(SharedString::from(format!(
                "{} — {}",
                tr("panels.ohpm_readme_image_restricted")(),
                alt
            )))
            .flex_1()
            .min_w(px(0.))
            .whitespace_normal()
            .text_size(px(11.5))
            .line_height(LineHeight::Normal)
            .text_color(move || theme().muted_foreground),
        )
        .into_element()
}

fn markdown_view(prefix: &'static str, markdown: String, source_url: Option<String>) -> AnyElement {
    let styles = crate::modals::documentation::doc_font_styles(12.5);
    let source = source_url;
    text_view()
        .test_id(prefix)
        .markdown(move || Some(SharedString::from(markdown.clone())))
        .selectable(true)
        .styles(styles)
        .code_block_actions(vec![TextViewCodeAction::new("copy").with_label(
            SharedString::from(nsh_core::t!("panels.ohpm_readme_copy_code")),
        )])
        .on_link_press(open_link_event)
        .render_image(
            move |ctx: &nsh_core::element::InContext<Image, TextViewImageContext>| {
                image_view(prefix, &ctx.0, source.as_deref())
            },
        )
        .into_element()
}

fn image_notice(prefix: &'static str, on_dismiss: fn()) -> AnyElement {
    view()
        .test_id(&format!("{prefix}.notice"))
        .w_full()
        .flex_row()
        .items_start()
        .gap_2()
        .p_2()
        .rounded(move || theme().radius)
        .bg(move || theme().muted)
        .border_1()
        .border_color(move || theme().border)
        .child(lucide_icon(Lucide::Info, 13., move || {
            color(theme().muted_foreground)
        }))
        .child(
            text(tr("panels.ohpm_readme_image_notice"))
                .flex_1()
                .min_w(px(0.))
                .whitespace_normal()
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
        .child(
            icon_button(
                Lucide::X,
                tr("panels.ohpm_readme_notice_dismiss"),
                || false,
                on_dismiss,
            )
            .test_id(&format!("{prefix}.notice.dismiss")),
        )
        .into_element()
}

fn status_row(key: &'static str, id: &str, retry: Option<fn()>) -> AnyElement {
    let mut row = view()
        .test_id(id)
        .w_full()
        .flex_row()
        .items_start()
        .gap_2()
        .child(lucide_icon(Lucide::Info, 13., move || {
            color(theme().muted_foreground)
        }))
        .child(
            text(tr(key))
                .flex_1()
                .min_w(px(0.))
                .whitespace_normal()
                .text_size(px(12.))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        );
    if let Some(retry) = retry {
        row = row.child(
            secondary_button(tr("panels.ohpm_readme_retry"), retry).test_id(&format!("{id}.retry")),
        );
    }
    row.into_element()
}

pub(crate) fn readme_panel(
    prefix: &'static str,
    state: ReadmeState,
    notice_dismissed: bool,
    on_dismiss: fn(),
    on_retry: Option<fn()>,
) -> AnyElement {
    match state {
        ReadmeState::Loading => view()
            .test_id(&format!("{prefix}.loading"))
            .w_full()
            .flex_row()
            .items_center()
            .gap_2()
            .child(spinner_icon(14., move || color(theme().ring)))
            .child(
                text(tr("panels.ohpm_readme_loading"))
                    .text_size(px(12.))
                    .text_color(move || theme().muted_foreground),
            )
            .into_element(),
        ReadmeState::Failed(error) => {
            log::debug!("OHPM package README request failed: {error}");
            status_row(
                "panels.ohpm_readme_load_failed",
                &format!("{prefix}.failed"),
                on_retry,
            )
        }
        ReadmeState::Unavailable => status_row(
            "panels.ohpm_readme_unavailable",
            &format!("{prefix}.unavailable"),
            None,
        ),
        ReadmeState::Empty => {
            status_row("panels.ohpm_readme_empty", &format!("{prefix}.empty"), None)
        }
        ReadmeState::Ready {
            content,
            source_url,
        } => {
            let mut column = view().w_full().flex_col().gap_2();
            if !notice_dismissed && has_restricted_images(&content, source_url.as_deref()) {
                column = column.child(image_notice(prefix, on_dismiss));
            }
            column
                .child(markdown_view(prefix, content, source_url))
                .into_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readme_images_are_limited_to_the_source_origin() {
        let source = Some("https://content.example.test/readme.md");
        assert!(image_allowed(
            "https://content.example.test/img/logo.png",
            source
        ));
        assert!(image_allowed(
            "HTTPS://CONTENT.EXAMPLE.TEST:443/logo.png",
            source
        ));
        assert!(!image_allowed(
            "http://content.example.test/logo.png",
            source
        ));
        assert!(!image_allowed("https://cdn.other.test/logo.png", source));
        assert!(!image_allowed(
            "https://content.example.test:8443/logo.png",
            source
        ));
        assert!(!image_allowed("./screenshots/logo.png", source));
        assert!(!image_allowed("//content.example.test/logo.png", source));
        assert!(!image_allowed("data:image/png;base64,AAAA", source));
        assert!(!image_allowed("javascript:alert(1)", source));
        assert!(!image_allowed(
            "https://user@content.example.test/logo.png",
            source
        ));
        assert!(!image_allowed(
            "https://content.example.test/logo.png",
            None
        ));

        let loopback = Some("http://127.0.0.1:8123/README.md");
        assert!(image_allowed("http://127.0.0.1:8123/diagram.png", loopback));
        assert!(!image_allowed(
            "http://127.0.0.1:9999/diagram.png",
            loopback
        ));
        assert!(!image_allowed(
            "http://localhost:8123/diagram.png",
            loopback
        ));
    }

    #[test]
    fn readme_links_only_open_absolute_web_urls() {
        assert_eq!(
            classify_link(" https://example.test/guide "),
            Some("https://example.test/guide".to_owned())
        );
        assert_eq!(
            classify_link("http://127.0.0.1:8080/doc"),
            Some("http://127.0.0.1:8080/doc".to_owned())
        );
        for invalid in [
            "#section",
            "docs/guide.md",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,hi",
            "mailto:dev@example.test",
            "https://",
            "https://example.test/has space",
        ] {
            assert_eq!(classify_link(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn readme_notice_tracks_restricted_markdown_images() {
        let source = Some("https://registry.example.test/readme.md");
        assert!(!has_restricted_images("# Title\n\nNo images here.", source));
        assert!(!has_restricted_images(
            "![Logo](https://registry.example.test/logo.png)",
            source
        ));
        assert!(has_restricted_images(
            "![Logo](https://cdn.other.test/logo.png)",
            source
        ));
        assert!(has_restricted_images("![Logo](./logo.png)", source));
        assert!(has_restricted_images(
            "![Logo](https://registry.example.test/logo.png)",
            None
        ));
        assert!(has_restricted_images(
            "<p><img src=\"https://cdn.other.test/logo.png\" alt=\"Logo\"></p>",
            source
        ));
        assert!(!has_restricted_images(
            "[ref]: https://registry.example.test/logo.png\n\n![Logo][ref]",
            source
        ));
        assert!(has_restricted_images(
            "[ref]: https://cdn.other.test/logo.png\n\n![Logo][ref]",
            source
        ));
        assert!(has_restricted_images("![Logo][missing]", source));
    }
}
