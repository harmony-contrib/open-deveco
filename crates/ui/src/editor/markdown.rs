//! Safe Markdown live preview rendered with native NSH elements from an
//! `mdast` tree (`markdown::to_mdast`). Never executes HTML or scripts, and
//! restricts relative images and local links to the owning workspace folder.
mod assets;
mod scroll;
use crate::{
    controls::{hint_tooltip, scope_chip},
    editor::CodeViewTypography,
    i18n::tr,
    services::app_services,
    store,
};
use assets::{inline_image, open_link};
use markdown::{ParseOptions, mdast::Node, to_mdast};
use nsh_base::theme;
use nsh_core::{AccessibilityRole, LineHeight, RevealOptions, ScrollAlignment, prelude::*};
pub(super) use scroll::ScrollSync;
use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum PreviewMode {
    #[default]
    Split,
    Editor,
    Preview,
}

pub(crate) fn is_markdown_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("md" | "markdown" | "mdown" | "mkd" | "mkdn" | "mdx")
    )
}

/// Lexical filter only. Check canonical paths on a worker before opening.
/// Returns `None` for traversal attempts (`..`) that escape the workspace.
pub(crate) fn resolve_project_path(
    base_file: &Path,
    project_root: &Path,
    raw: &str,
) -> Option<PathBuf> {
    let trimmed = raw
        .split('#')
        .next()
        .unwrap_or(raw)
        .split('?')
        .next()
        .unwrap_or(raw)
        .trim();
    if trimmed.is_empty() || trimmed.contains(':') || !base_file.starts_with(project_root) {
        return None;
    }
    let rel = Path::new(trimmed);
    if rel.is_absolute() {
        return None;
    }
    let base_dir = base_file.parent().unwrap_or(project_root);
    let mut normalized = base_dir.to_path_buf();
    for comp in rel.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if normalized == project_root || !normalized.pop() {
                    return None;
                }
            }
            Component::Normal(seg) => normalized.push(seg),
            _ => return None,
        }
    }
    normalized.starts_with(project_root).then_some(normalized)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MarkdownLinkTarget {
    External(String),
    SameDocument {
        anchor: String,
    },
    ProjectFile {
        path: PathBuf,
        anchor: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParsedHeading {
    pub(super) slug: String,
    pub(super) line: usize,
    pub(super) start_offset: usize,
}

#[derive(Clone)]
struct DocumentHeading {
    slug: String,
    start_offset: usize,
    laid_out: Arc<AtomicBool>,
    element: ElementRef,
}

#[derive(Clone, Copy)]
pub(super) struct AnchorRegistry {
    headings: Stored<Vec<DocumentHeading>>,
    sync: ScrollSync,
}

#[derive(Default, Clone, PartialEq)]
struct PendingAnchor {
    path: Option<PathBuf>,
    anchor: String,
    revision: u64,
    set_at: Option<Instant>,
}

struct ParsedDocument {
    root: Node,
    headings: Vec<ParsedHeading>,
}

impl PendingAnchor {
    fn is_valid(&self) -> bool {
        !self.anchor.is_empty()
            && self
                .set_at
                .is_some_and(|at| at.elapsed() < Duration::from_secs(5))
    }

    fn is_active_for(&self, current_path: &Path, slug: &str) -> bool {
        self.is_valid()
            && self.anchor == slug
            && self
                .path
                .as_ref()
                .is_some_and(|target| same_document_path(target, current_path))
    }
}

impl AnchorRegistry {
    fn replace(self, next: Vec<DocumentHeading>) {
        self.headings.replace(next);
    }

    fn heading_for(self, start_offset: usize) -> Option<DocumentHeading> {
        self.headings.with(|list| {
            list.iter()
                .find(|h| h.start_offset == start_offset)
                .cloned()
        })
    }

    pub(super) fn jump(self, anchor: &str, label: &str) {
        if anchor.is_empty() {
            store::set_status_custom(missing_anchor_message(label));
            return;
        }
        let target = self
            .headings
            .with(|list| list.iter().find(|h| h.slug == anchor).map(|h| h.element));
        let Some(element) = target else {
            store::set_status_custom(missing_anchor_message(label));
            return;
        };
        self.sync.hold_anchor_scroll(Duration::from_millis(300));
        element.reveal(
            RevealOptions::default()
                .vertical(ScrollAlignment::Start)
                .animated(false),
        );
    }

    pub(super) fn scroll_top(self) {
        self.sync.hold_anchor_scroll(Duration::from_millis(300));
        self.sync.preview.scroll_to(point(px(0.), px(0.)), false);
    }
}

pub(super) fn is_external_link(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

/// Decodes UTF-8 `%XX` escapes in a URL fragment without mapping `+` to spaces.
pub(crate) fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(hi) = (bytes[i + 1] as char).to_digit(16)
            && let Some(lo) = (bytes[i + 2] as char).to_digit(16)
        {
            out.push(((hi << 4) | lo) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Normalizes a clicked `#fragment` anchor for lookup against GFM heading slugs.
pub(crate) fn normalize_anchor(fragment: &str) -> String {
    let decoded = percent_decode(fragment.strip_prefix('#').unwrap_or(fragment));
    let mut out = String::with_capacity(decoded.len());
    for ch in decoded.trim().chars().flat_map(char::to_lowercase) {
        if matches!(ch, ' ' | '\t') {
            out.push('-');
        } else {
            out.push(ch);
        }
    }
    out
}

/// Converts heading text into a GFM-compatible slug keeping alphanumeric Unicode characters.
pub(crate) fn heading_slug(text: &str) -> String {
    let mut slug = String::new();
    for ch in text.trim().chars().flat_map(char::to_lowercase) {
        if ch.is_alphanumeric() || ch == '_' || ch == '-' {
            slug.push(ch);
        } else if ch == ' ' {
            slug.push('-');
        }
    }
    slug
}

fn unique_slug(
    base: String,
    used: &mut HashSet<String>,
    counts: &mut HashMap<String, usize>,
) -> String {
    if base.is_empty() {
        return String::new();
    }
    if used.insert(base.clone()) {
        counts.entry(base.clone()).or_insert(0);
        return base;
    }
    let next = counts.entry(base.clone()).or_insert(0);
    loop {
        *next += 1;
        let candidate = format!("{base}-{}", *next);
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
}

fn collect_headings(
    node: &Node,
    used: &mut HashSet<String>,
    counts: &mut HashMap<String, usize>,
    out: &mut Vec<ParsedHeading>,
) {
    if let Node::Heading(_) = node {
        let slug = unique_slug(heading_slug(&plain_text(node)), used, counts);
        if !slug.is_empty() {
            let (line, start_offset) = node
                .position()
                .map_or((1, 0), |p| (p.start.line, p.start.offset));
            out.push(ParsedHeading {
                slug,
                line,
                start_offset,
            });
        }
        return;
    }
    if let Some(children) = node.children() {
        for child in children {
            collect_headings(child, used, counts, out);
        }
    }
}

fn parse_markdown_document(source: &str) -> Result<ParsedDocument, String> {
    let mut opts = ParseOptions::gfm();
    opts.constructs.frontmatter = true;
    let normalized = store::format::display(SharedString::from(source.to_owned()));
    let root = to_mdast(&normalized, &opts).map_err(|e| e.to_string())?;
    let mut used = HashSet::new();
    let mut counts = HashMap::new();
    let mut headings = Vec::new();
    collect_headings(&root, &mut used, &mut counts, &mut headings);
    Ok(ParsedDocument { root, headings })
}

pub(super) fn find_heading_target(
    source: &str,
    normalized_anchor: &str,
) -> Result<Option<(String, usize)>, String> {
    if normalized_anchor.is_empty() {
        return Ok(None);
    }
    let parsed = parse_markdown_document(source)?;
    Ok(parsed
        .headings
        .into_iter()
        .find(|heading| heading.slug == normalized_anchor)
        .map(|heading| (heading.slug, heading.line)))
}

/// Resolves external links, same-document `#anchor` links, and in-project file links while
/// preserving `#fragment` anchors and workspace boundary checks.
pub(crate) fn resolve_markdown_link(
    base_file: &Path,
    project_root: &Path,
    raw: &str,
) -> Option<MarkdownLinkTarget> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_external_link(trimmed) {
        return Some(MarkdownLinkTarget::External(trimmed.to_owned()));
    }
    if let Some((before_hash, fragment)) = trimmed.split_once('#') {
        if before_hash.trim().is_empty() {
            return Some(MarkdownLinkTarget::SameDocument {
                anchor: normalize_anchor(fragment),
            });
        }
        let path = resolve_project_path(base_file, project_root, before_hash)?;
        return Some(MarkdownLinkTarget::ProjectFile {
            path,
            anchor: Some(normalize_anchor(fragment)),
        });
    }
    let path = resolve_project_path(base_file, project_root, trimmed)?;
    Some(MarkdownLinkTarget::ProjectFile { path, anchor: None })
}

pub(super) fn same_document_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (
        open_deveco_core::path::canonicalize_clean(a),
        open_deveco_core::path::canonicalize_clean(b),
    ) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

pub(super) fn missing_anchor_message(label: &str) -> String {
    format!("{label}: {}", nsh_core::t!("markdown.anchor_missing"))
}

pub(super) fn request_pending_anchor(path: PathBuf, anchor: String) {
    crate::projects::local::<PendingAnchor>().update(|pending| {
        pending.path = Some(path);
        pending.anchor = anchor;
        pending.revision = pending.revision.wrapping_add(1);
        pending.set_at = Some(Instant::now());
    });
}

pub(super) fn clear_pending_anchor() {
    crate::projects::local::<PendingAnchor>().set(PendingAnchor::default());
}

fn try_consume_pending(current_path: &Path, slug: &str, element: &ElementRef, sync: ScrollSync) {
    if slug.is_empty() {
        return;
    }
    let pending_sig = crate::projects::local::<PendingAnchor>();
    let pending = pending_sig.get_untracked();
    if pending.is_active_for(current_path, slug) {
        pending_sig.set(PendingAnchor::default());
        sync.hold_anchor_scroll(Duration::from_millis(300));
        element.reveal(
            RevealOptions::default()
                .vertical(ScrollAlignment::Start)
                .animated(false),
        );
    }
}

fn plain_text(node: &Node) -> String {
    let mut out = String::new();
    collect_text(node, &mut out);
    out
}

fn collect_text(node: &Node, out: &mut String) {
    match node {
        Node::Text(t) => out.push_str(&t.value),
        Node::InlineCode(c) => out.push_str(&c.value),
        Node::Code(c) => out.push_str(&c.value),
        Node::Break(_) => out.push('\n'),
        Node::Image(img) => out.push_str(&img.alt),
        other => {
            if let Some(children) = other.children() {
                for child in children {
                    collect_text(child, out);
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct InlineStyle {
    size: f32,
    weight: FontWeight,
    italic: bool,
    strike: bool,
    link: bool,
}

impl InlineStyle {
    fn paragraph() -> Self {
        Self {
            size: 13.5,
            weight: FontWeight::NORMAL,
            italic: false,
            strike: false,
            link: false,
        }
    }

    fn heading(size: f32) -> Self {
        Self {
            size,
            weight: FontWeight::BOLD,
            italic: false,
            strike: false,
            link: false,
        }
    }

    fn table_cell(header: bool) -> Self {
        Self {
            size: 12.5,
            weight: if header {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            },
            italic: false,
            strike: false,
            link: false,
        }
    }

    fn bold(self) -> Self {
        Self {
            weight: FontWeight::BOLD,
            ..self
        }
    }

    fn italic_style(self) -> Self {
        Self {
            italic: true,
            ..self
        }
    }

    fn struck(self) -> Self {
        Self {
            strike: true,
            ..self
        }
    }

    fn linked(self) -> Self {
        Self { link: true, ..self }
    }
}

fn is_rich_inline(node: &Node) -> bool {
    match node {
        Node::InlineCode(_)
        | Node::Link(_)
        | Node::Image(_)
        | Node::Strong(_)
        | Node::Emphasis(_)
        | Node::Delete(_) => true,
        other => other
            .children()
            .is_some_and(|cs| cs.iter().any(is_rich_inline)),
    }
}

fn has_rich_inline(nodes: &[Node]) -> bool {
    nodes.iter().any(is_rich_inline)
}

fn apply_text_style(elem: Text, style: InlineStyle) -> Text {
    let mut elem = elem
        .text_size(px(style.size))
        .line_height(LineHeight::Normal)
        .font_weight(style.weight);
    if style.italic {
        elem = elem.italic();
    }
    if style.strike {
        elem = elem.line_through();
    }
    if style.link {
        elem.underline().text_color(crate::theme::link)
    } else if style.strike {
        elem.text_color(|| theme().muted_foreground)
    } else {
        elem.text_color(|| theme().foreground)
    }
}

fn configure_link<E: Interactive + Accessible + Styled>(
    elem: E,
    shown: String,
    link: &markdown::mdast::Link,
    base_file: &Path,
    anchors: AnchorRegistry,
) -> AnyElement {
    let url = link.url.clone();
    let tip = link
        .title
        .as_deref()
        .filter(|title| !title.is_empty())
        .map(|title| format!("{title} ({url})"))
        .unwrap_or_else(|| url.clone());
    let base = base_file.to_path_buf();
    elem.cursor_pointer()
        .role(AccessibilityRole::Link)
        .accessible(true)
        .focusable(true)
        .label(SharedString::from(shown))
        .hover(|s| s.opacity(0.8))
        .focus_visible(|s| {
            s.outline(px(2.))
                .outline_color(|| theme().ring)
                .rounded(px(2.))
        })
        .tooltip(hint_tooltip(SharedString::from(tip)))
        .on_press(move || open_link(&base, &url, anchors))
        .into_element()
}

fn push_inline_children(
    children: &[Node],
    style: InlineStyle,
    base_file: &Path,
    anchors: AnchorRegistry,
    out: &mut Vec<AnyElement>,
) {
    for child in children {
        push_inline_node(child, style, base_file, anchors, out);
    }
}

fn push_inline_node(
    node: &Node,
    style: InlineStyle,
    base_file: &Path,
    anchors: AnchorRegistry,
    out: &mut Vec<AnyElement>,
) {
    match node {
        Node::Text(t) => {
            if !t.value.is_empty() {
                out.push(apply_text_style(text(t.value.clone()), style).into_element());
            }
        }
        Node::Strong(s) => {
            push_inline_children(&s.children, style.bold(), base_file, anchors, out);
        }
        Node::Emphasis(e) => {
            push_inline_children(&e.children, style.italic_style(), base_file, anchors, out);
        }
        Node::Delete(d) => {
            push_inline_children(&d.children, style.struck(), base_file, anchors, out);
        }
        Node::InlineCode(c) => {
            let mut code = text(c.value.clone())
                .font_family("monospace")
                .text_size(px((style.size - 1.0).max(11.0)))
                .font_weight(style.weight)
                .text_color(crate::theme::link);
            if style.italic {
                code = code.italic();
            }
            if style.strike {
                code = code.line_through();
            }
            if style.link {
                code = code.underline();
            }
            out.push(
                view()
                    .px_1()
                    .rounded(px(3.))
                    .bg(|| theme().muted)
                    .child(code)
                    .into_element(),
            );
        }
        Node::Link(link) => {
            if style.link {
                push_inline_children(&link.children, style, base_file, anchors, out);
                return;
            }
            let link_style = style.linked();
            let label = plain_text(node);
            let shown = if label.is_empty() {
                link.url.clone()
            } else {
                label
            };
            if has_rich_inline(&link.children) {
                let mut inner = Vec::new();
                push_inline_children(&link.children, link_style, base_file, anchors, &mut inner);
                let row = view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .children(inner);
                out.push(configure_link(row, shown, link, base_file, anchors));
            } else {
                let elem = apply_text_style(text(shown.clone()), link_style);
                out.push(configure_link(elem, shown, link, base_file, anchors));
            }
        }
        Node::Image(img) => out.push(inline_image(base_file, img)),
        Node::Break(_) => out.push(view().w_full().h(px(2.)).into_element()),
        other => {
            if let Some(children) = other.children() {
                push_inline_children(children, style, base_file, anchors, out);
            } else {
                let fallback = plain_text(other);
                if !fallback.is_empty() {
                    out.push(apply_text_style(text(fallback), style).into_element());
                }
            }
        }
    }
}

fn render_inline_styled(
    children: &[Node],
    base_file: &Path,
    anchors: AnchorRegistry,
    style: InlineStyle,
) -> AnyElement {
    if !has_rich_inline(children) {
        let mut combined = String::new();
        for c in children {
            collect_text(c, &mut combined);
        }
        return apply_text_style(text(combined).w_full(), style).into_element();
    }
    let mut elements = Vec::new();
    push_inline_children(children, style, base_file, anchors, &mut elements);
    view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1()
        .children(elements)
        .into_element()
}

fn render_inline(children: &[Node], base_file: &Path, anchors: AnchorRegistry) -> AnyElement {
    render_inline_styled(children, base_file, anchors, InlineStyle::paragraph())
}

fn code_language(hint: &str) -> SharedString {
    let services = app_services();
    let catalog = services.plugins.catalog();
    code_language_for(hint, &catalog, services.syntax.as_ref())
}

fn code_language_for(
    hint: &str,
    catalog: &open_deveco_core::plugin::Catalog,
    syntax: &dyn open_deveco_core::SyntaxService,
) -> SharedString {
    let raw = hint.trim();
    let token = raw
        .split(|c: char| c.is_ascii_whitespace() || matches!(c, ',' | ';'))
        .next()
        .unwrap_or(raw)
        .trim();
    let lower = token.to_ascii_lowercase();
    if let Some((index, lang)) = catalog.languages.iter().enumerate().find(|(_, l)| {
        l.targets.is_empty()
            && l.is_highlighted()
            && ((!l.code_fence_block_name.is_empty()
                && l.code_fence_block_name.eq_ignore_ascii_case(token))
                || l.id.eq_ignore_ascii_case(token)
                || l.name.eq_ignore_ascii_case(token)
                || l.extensions.iter().any(|e| e.eq_ignore_ascii_case(token)))
    }) {
        return crate::highlighter::plugin_slot_name(index, catalog.generation, lang).into();
    }
    match lower.as_str() {
        "" | "txt" | "text" => "plaintext".into(),
        "c++" => "cpp".into(),
        "shell" => "bash".into(),
        "ets" => "arkts".into(),
        "ts" => "typescript".into(),
        "js" => "javascript".into(),
        _ => syntax
            .language_for_path(Path::new(&format!("snippet.{lower}")))
            .map(SharedString::from)
            .unwrap_or_else(|| lower.into()),
    }
}

fn render_code_block(lang: Option<&str>, code: &str) -> AnyElement {
    let language = code_language(lang.unwrap_or_default());
    let badge = lang
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.trim().to_owned());
    let mut box_view = view()
        .w_full()
        .p_2()
        .gap_1()
        .flex_col()
        .rounded(px(6.))
        .bg(|| theme().muted)
        .border_1()
        .border_color(|| theme().border);
    if let Some(label) = badge {
        box_view = box_view.child(
            text(label)
                .text_size(px(10.5))
                .text_color(|| theme().muted_foreground),
        );
    }
    box_view
        .child(
            // Use the same asynchronous language factories and theme as
            // source tabs. No second parse or discarded captures on the UI.
            nsh_base::editor()
                .test_id("markdown-code")
                .accessibility_label(tr("markdown.code_block"))
                .classes(crate::theme::editor_classes())
                .w_full()
                .h(px(code.lines().count().clamp(1, 18) as f32 * 19. + 14.))
                .read_only(true)
                .line_numbers(false)
                .scroll_beyond_last_line(nsh_base::editor::EditorScrollBeyond::None)
                .language(Some(language))
                .value(Some(SharedString::from(code.to_owned())))
                .font_family(Some(SharedString::from("monospace")))
                .fixed_code_typography(12.5, 19.)
                .bg(|| crate::theme::role("editor-background"))
                .text_color(|| crate::theme::role("editor-foreground")),
        )
        .into_element()
}

fn render_block(
    node: &Node,
    base_file: &Path,
    anchors: AnchorRegistry,
    depth: usize,
) -> AnyElement {
    if depth > 16 {
        return view().into_element();
    }
    match node {
        Node::Heading(h) => {
            let size = match h.depth {
                1 => 22.,
                2 => 18.5,
                3 => 16.,
                4 => 14.5,
                _ => 13.5,
            };
            let mut heading = view()
                .w_full()
                .pt_2()
                .pb_1()
                .role(AccessibilityRole::Header)
                .when(h.depth <= 2, |v| {
                    v.border_b_1().border_color(|| theme().border)
                });
            if let Some(info) = node
                .position()
                .and_then(|pos| anchors.heading_for(pos.start.offset))
                .filter(|info| !info.slug.is_empty())
            {
                let slug = info.slug.clone();
                let el = info.element;
                let laid_out = Arc::clone(&info.laid_out);
                let heading_path = base_file.to_path_buf();
                let sync = anchors.sync;
                heading = heading
                    .test_id(&format!("markdown-heading-{slug}"))
                    .element_ref(&info.element)
                    .on_layout(move |_: &Bounds<Points>| {
                        laid_out.store(true, Ordering::Release);
                        try_consume_pending(&heading_path, &slug, &el, sync);
                    });
            }
            heading
                .child(render_inline_styled(
                    &h.children,
                    base_file,
                    anchors,
                    InlineStyle::heading(size),
                ))
                .into_element()
        }
        Node::Paragraph(p) => render_inline(&p.children, base_file, anchors),
        Node::Code(c) => render_code_block(c.lang.as_deref(), &c.value),
        Node::Blockquote(bq) => view()
            .w_full()
            .pl_3()
            .py_1()
            .border_l(px(2.))
            .border_color(|| theme().primary)
            .bg(|| theme().muted.opacity(0.45))
            .flex_col()
            .gap_1()
            .children(
                bq.children
                    .iter()
                    .map(|c| render_block(c, base_file, anchors, depth + 1)),
            )
            .into_element(),
        Node::List(list) => view()
            .w_full()
            .pl_3()
            .flex_col()
            .gap_1()
            .children(list.children.iter().enumerate().map(|(i, item)| {
                let marker = if let Node::ListItem(li) = item {
                    if let Some(checked) = li.checked {
                        if checked { "☑" } else { "☐" }.to_owned()
                    } else if list.ordered {
                        format!("{}.", list.start.unwrap_or(1) as usize + i)
                    } else {
                        "•".to_owned()
                    }
                } else {
                    "•".to_owned()
                };
                view()
                    .w_full()
                    .flex_row()
                    .items_start()
                    .gap_2()
                    .child(
                        text(marker)
                            .w(px(18.))
                            .text_size(px(13.))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        view().flex_1().min_w(px(0.)).flex_col().gap_1().children(
                            item.children()
                                .map(|cs| {
                                    cs.iter()
                                        .map(|c| render_block(c, base_file, anchors, depth + 1))
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default(),
                        ),
                    )
            }))
            .into_element(),
        Node::Table(table) => {
            let mut tbl = view()
                .w_full()
                .flex_col()
                .border_1()
                .border_color(|| theme().border)
                .rounded(px(4.))
                .overflow_hidden();
            for (row_idx, row_node) in table.children.iter().enumerate() {
                if let Node::TableRow(tr) = row_node {
                    let mut row_view = view()
                        .w_full()
                        .flex_row()
                        .when(row_idx == 0, |v| v.bg(|| theme().muted))
                        .when(row_idx > 0, |v| {
                            v.border_t_1().border_color(|| theme().border)
                        });
                    for cell in &tr.children {
                        row_view =
                            row_view.child(view().flex_1().min_w(px(0.)).px_2().py_1().child(
                                render_inline_styled(
                                    cell.children().map_or(&[][..], Vec::as_slice),
                                    base_file,
                                    anchors,
                                    InlineStyle::table_cell(row_idx == 0),
                                ),
                            ));
                    }
                    tbl = tbl.child(row_view);
                }
            }
            tbl.into_element()
        }
        Node::ThematicBreak(_) => view()
            .w_full()
            .h(px(1.))
            .my_1()
            .bg(|| theme().border)
            .into_element(),
        Node::Yaml(y) => view()
            .w_full()
            .p_2()
            .rounded(px(4.))
            .bg(|| theme().muted)
            .border_1()
            .border_color(|| theme().border)
            .flex_col()
            .gap_0p5()
            .child(
                text(tr("markdown.front_matter"))
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().muted_foreground),
            )
            .child(
                text(y.value.clone())
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground),
            )
            .into_element(),
        Node::Toml(t) => view()
            .w_full()
            .p_2()
            .rounded(px(4.))
            .bg(|| theme().muted)
            .border_1()
            .border_color(|| theme().border)
            .child(
                text(t.value.clone())
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground),
            )
            .into_element(),
        // Raw HTML is intentionally displayed as escaped text and never executed.
        Node::Html(h) => text(h.value.clone())
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground)
            .into_element(),
        _ => view().into_element(),
    }
}

pub(crate) fn preview_toolbar(mode: Signal<PreviewMode>) -> impl IntoElement {
    view()
        .h(px(28.))
        .w_full()
        .px_2()
        .flex_row()
        .items_center()
        .justify_between()
        .bg(|| theme().sidebar)
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            text(tr("markdown.preview"))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(scope_chip(
                    tr("markdown.mode_editor"),
                    move || mode.get() == PreviewMode::Editor,
                    move || mode.set(PreviewMode::Editor),
                ))
                .child(scope_chip(
                    tr("markdown.mode_split"),
                    move || mode.get() == PreviewMode::Split,
                    move || mode.set(PreviewMode::Split),
                ))
                .child(scope_chip(
                    tr("markdown.mode_preview"),
                    move || mode.get() == PreviewMode::Preview,
                    move || mode.set(PreviewMode::Preview),
                )),
        )
}

pub(super) fn markdown_preview_view(
    path: PathBuf,
    split: impl Into<crate::store::GroupId>,
    sync: ScrollSync,
) -> impl IntoElement {
    let split = split.into();
    let content_h = signal(0f32);
    let view_h = signal(0f32);
    let anchors = AnchorRegistry {
        headings: stored(Vec::new()),
        sync,
    };
    let effect_path = path.clone();
    effect(move || {
        let pending = crate::projects::local::<PendingAnchor>().get();
        if !pending.is_valid() {
            return;
        }
        let Some(target) = pending.path.as_ref() else {
            return;
        };
        if !same_document_path(target, &effect_path) {
            return;
        }
        // Prevent initial editor line jump from overriding the pending heading reveal.
        sync.hold_anchor_scroll(Duration::from_millis(800));
        let found = anchors.headings.with(|list| {
            list.iter()
                .find(|h| h.slug == pending.anchor)
                .map(|h| (h.element, h.laid_out.load(Ordering::Acquire)))
        });
        if let Some((el, true)) = found {
            clear_pending_anchor();
            sync.hold_anchor_scroll(Duration::from_millis(300));
            el.reveal(
                RevealOptions::default()
                    .vertical(ScrollAlignment::Start)
                    .animated(false),
            );
        }
    });
    effect(move || {
        sync.preview_resized(content_h.get() - view_h.get());
    });
    let content = computed(move || store::pane_content(split));
    let document = signal_with(
        None::<Result<Arc<ParsedDocument>, String>>,
        SignalEquals::Never,
    );
    effect(move || {
        // A new buffer revision disposes the previous effect and its task.
        // Keep the old rendered document until the new tree is ready.
        let value = content.get();
        spawn(async move {
            let result = blocking(move || parse_markdown_document(value.as_str()).map(Arc::new))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);
            document.set(Some(result));
        });
    });
    scroll()
        .test_id("markdown-preview")
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .bg(|| theme().card)
        .element_ref(&sync.preview)
        .on_layout(move |b: &Bounds<Points>| view_h.set(b.size.height.0))
        .on_scroll(move |e: &nsh_core::element::ScrollEvent| sync.preview_scrolled(e))
        .child(
            view()
                .w_full()
                .p_4()
                .gap_2()
                .flex_col()
                .on_layout(move |b: &Bounds<Points>| content_h.set(b.size.height.0))
                .child(dynamic(move || match document.get() {
                    Some(Ok(parsed)) => {
                        let doc_headings = parsed
                            .headings
                            .iter()
                            .map(|h| DocumentHeading {
                                slug: h.slug.clone(),
                                start_offset: h.start_offset,
                                laid_out: Arc::new(AtomicBool::new(false)),
                                element: element_ref(),
                            })
                            .collect();
                        anchors.replace(doc_headings);
                        match &parsed.root {
                            Node::Root(root) => {
                                sync.reset_blocks(root.children.len());
                                view()
                                    .w_full()
                                    .flex_col()
                                    .gap_2()
                                    .children(root.children.iter().enumerate().map(|(index, c)| {
                                        let line = c.position().map_or(1, |p| p.start.line);
                                        view()
                                            .w_full()
                                            .flex_col()
                                            .on_layout(move |b: &Bounds<Points>| {
                                                sync.block(index, line, b.origin.y.0);
                                            })
                                            .child(render_block(c, &path, anchors, 0))
                                    }))
                                    .into_element()
                            }
                            other => render_block(other, &path, anchors, 0),
                        }
                    }
                    Some(Err(err)) => text(err)
                        .text_size(px(12.))
                        .text_color(|| theme().destructive)
                        .into_element(),
                    None => view().into_element(),
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_only_in_project_relative_markdown_paths() {
        let root = Path::new("/tmp/open-deveco-md-test");
        let base = Path::new("/tmp/open-deveco-md-test/docs/guide.md");
        assert_eq!(
            resolve_project_path(base, root, "./img/logo.png"),
            Some(PathBuf::from("/tmp/open-deveco-md-test/docs/img/logo.png"))
        );
        assert_eq!(resolve_project_path(base, root, "../../etc/passwd"), None);
        assert_eq!(
            resolve_project_path(base, root, "https://example.com"),
            None
        );
        assert_eq!(resolve_project_path(base, root, "file:///secret"), None);
        assert_eq!(
            resolve_project_path(base, root, "data:image/png;base64,AAAA"),
            None
        );
        assert_eq!(
            resolve_project_path(base, Path::new("/different"), "logo.png"),
            None
        );
        assert_eq!(
            resolve_project_path(base, root, "../assets/a.png?raw=1#x"),
            Some(root.join("assets/a.png"))
        );
    }

    #[test]
    fn code_fence_block_name_resolves_plugin_slot_language() {
        use open_deveco_core::{
            NoSyntax,
            plugin::{Catalog, Language},
        };
        let lang = Language {
            id: "zed_zig".into(),
            name: "Zig".into(),
            code_fence_block_name: "ziglang".into(),
            grammar_wasm: "grammars/zig.wasm".into(),
            ..Default::default()
        };
        let catalog = Catalog {
            generation: 3,
            languages: vec![lang.clone()],
            ..Default::default()
        };
        let expected = crate::highlighter::plugin_slot_name(0, 3, &lang);
        assert_eq!(
            code_language_for("ziglang,no_run", &catalog, &NoSyntax).as_ref(),
            expected
        );
    }

    #[component]
    fn Viewer() -> impl IntoElement {
        use crate::plugins::EditorTarget;
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::highlighter::register_ide_languages();
        store::seed_dirty_project_file("GUIDE.md");
        let example = "*emphasized* and `inline`\n\n```ets\nconst x = 12\n```\n\n";
        store::update_active_content(format!("{example}{}", "paragraph\n\n".repeat(90)).into());
        let status = signal(false);
        view()
            .size_full()
            .flex_col()
            .child(crate::controls::secondary_button(
                "Inspect source",
                move || {
                    let (_, editor) = EditorTarget::Primary.api().unwrap();
                    status.set(editor.scroll_offset().y > px(0.));
                },
            ))
            .child(text(move || format!("Scrolled {}", status.get())))
            .child(crate::controls::secondary_button("Go to top", || {
                let (_, editor) = EditorTarget::Primary.api().unwrap();
                editor.set_scroll_offset(point(px(0.), px(0.)));
            }))
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn markdown_preview_syncs_with_the_source_and_renders_native_code() -> Result<(), String> {
        use std::time::Duration;
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Viewer>());
        config.viewport = nsh_engine::Size::new(px(980.), px(570.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:markdown-code")?;
        app.scroll("id:markdown-preview", px(100.))?;
        for _ in 0..300 {
            app.press("Inspect source")?;
            if app.screen().shows("Scrolled true") {
                break;
            }
            app.next_change(std::time::Duration::from_millis(20))?;
        }
        app.wait_for("Scrolled true")?;
        app.press("Go to top")?;
        for _ in 0..300 {
            app.press("Inspect source")?;
            if app.screen().shows("Scrolled false") {
                break;
            }
            app.next_change(std::time::Duration::from_millis(20))?;
        }
        app.wait_for("Scrolled false")?;
        app.press("Preview")?;
        app.wait_for_gone("id:workspace-editor", Duration::from_secs(1))?;
        app.wait_for("id:markdown-code")?;
        assert!(app.screen().span_style("text:emphasized")?.italic);
        assert!(
            app.screen()
                .span_style("text:inline")?
                .font_family
                .is_some()
        );
        assert_eq!(code_language("ETS"), "arkts");
        assert_eq!(code_language("ts"), "typescript");
        app.press("Editor")?;
        app.wait_for_gone("id:markdown-preview", Duration::from_secs(1))?;
        app.wait_for("id:workspace-editor")
    }

    #[test]
    fn resolves_markdown_links_with_anchors_and_boundary_checks() {
        let root = Path::new("/tmp/open-deveco-md-test");
        let base = Path::new("/tmp/open-deveco-md-test/docs/guide.md");
        assert_eq!(
            resolve_markdown_link(base, root, "https://example.com/docs#intro"),
            Some(MarkdownLinkTarget::External(
                "https://example.com/docs#intro".to_owned()
            ))
        );
        assert_eq!(
            resolve_markdown_link(base, root, "#install"),
            Some(MarkdownLinkTarget::SameDocument {
                anchor: "install".to_owned(),
            })
        );
        assert_eq!(
            resolve_markdown_link(base, root, "#%E5%AE%89%E8%A3%85%E6%8C%87%E5%8D%97"),
            Some(MarkdownLinkTarget::SameDocument {
                anchor: "安装指南".to_owned(),
            })
        );
        assert_eq!(
            resolve_markdown_link(base, root, "#Foo%20Bar"),
            Some(MarkdownLinkTarget::SameDocument {
                anchor: "foo-bar".to_owned(),
            })
        );
        assert_eq!(
            resolve_markdown_link(base, root, "#"),
            Some(MarkdownLinkTarget::SameDocument {
                anchor: String::new(),
            })
        );
        assert_eq!(
            resolve_markdown_link(base, root, "../README.md?raw=1#Install"),
            Some(MarkdownLinkTarget::ProjectFile {
                path: root.join("README.md"),
                anchor: Some("install".to_owned()),
            })
        );
        assert_eq!(
            resolve_markdown_link(base, root, "./other.md"),
            Some(MarkdownLinkTarget::ProjectFile {
                path: root.join("docs/other.md"),
                anchor: None,
            })
        );
        assert_eq!(
            resolve_markdown_link(base, root, "../../etc/passwd#x"),
            None
        );
        assert_eq!(
            resolve_markdown_link(base, root, "file:///etc/passwd#x"),
            None
        );
        assert_eq!(
            resolve_markdown_link(base, root, "javascript:alert(1)#x"),
            None
        );
        assert_eq!(resolve_markdown_link(base, root, "?raw=1#x"), None);
        assert_eq!(resolve_markdown_link(base, root, ""), None);
        assert_eq!(
            resolve_markdown_link(base, Path::new("/other-project"), "guide.md#install"),
            None
        );
    }

    #[test]
    fn heading_slugs_disambiguate_duplicates_and_unicode() {
        let doc = concat!(
            "# Install\n",
            "Body\n",
            "## Using `ohpm` CLI\n",
            "Body\n",
            "## Install\n",
            "Body\n",
            "## Install 1\n",
            "Body\n",
            "## Install\n",
            "Body\n",
            "## 安装指南\n",
            "Body\n",
            "## 安装指南\n",
            "Body\n",
            "> ## Quoted Section\n",
        );
        let parsed = parse_markdown_document(doc).expect("markdown parses");
        let got: Vec<(String, usize)> = parsed
            .headings
            .into_iter()
            .map(|h| (h.slug, h.line))
            .collect();
        assert_eq!(
            got,
            vec![
                ("install".to_owned(), 1),
                ("using-ohpm-cli".to_owned(), 3),
                ("install-1".to_owned(), 5),
                ("install-1-1".to_owned(), 7),
                ("install-2".to_owned(), 9),
                ("安装指南".to_owned(), 11),
                ("安装指南-1".to_owned(), 13),
                ("quoted-section".to_owned(), 15),
            ]
        );
        assert_eq!(
            find_heading_target(doc, &normalize_anchor("#install-1")).unwrap(),
            Some(("install-1".to_owned(), 5))
        );
        assert_eq!(
            find_heading_target(
                doc,
                &normalize_anchor("#%E5%AE%89%E8%A3%85%E6%8C%87%E5%8D%97")
            )
            .unwrap(),
            Some(("安装指南".to_owned(), 11))
        );
        assert_eq!(
            find_heading_target(doc, &normalize_anchor("#missing")).unwrap(),
            None
        );
        assert_eq!(find_heading_target(doc, "").unwrap(), None);
    }

    #[component]
    fn AnchorViewer() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        assert_ne!(crate::theme::link().light, theme().card.light);
        assert_ne!(crate::theme::link().dark, theme().card.dark);
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_dirty_project_file("GUIDE.md");
        let mut doc = String::from(
            "# Guide TOC\n\n\
            - [TOC Repeat 1](#repeat)\n\
            - [TOC Repeat 2](#repeat-1)\n\
            - [TOC CJK Encoded](#%E5%AE%89%E8%A3%85%E6%8C%87%E5%8D%97)\n\
            - [TOC Missing](#does-not-exist)\n\
            - [TOC Empty](#)\n\n\
            ## Repeat\n\n",
        );
        for i in 1..=32 {
            doc.push_str(&format!(
                "Filler paragraph number {i} for scroll testing.\n\n"
            ));
        }
        doc.push_str("## Repeat\n\nSecond repeat target body.\n\n");
        for i in 33..=56 {
            doc.push_str(&format!("More filler paragraph {i} before unicode.\n\n"));
        }
        doc.push_str("## 安装指南\n\n中文章节内容。\n");
        store::update_active_content(SharedString::from(doc));
        let sync = ScrollSync::new(false, signal(PreviewMode::Preview));
        view()
            .w(Points(720.))
            .h(Points(320.))
            .flex_col()
            .child(markdown_preview_view(
                PathBuf::from("GUIDE.md"),
                false,
                sync,
            ))
            .child(text(store::status_message).test_id("anchor-status"))
    }

    #[test]
    fn markdown_preview_toc_anchors_scroll_and_report_missing() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<AnchorViewer>());
        config.viewport = nsh_engine::Size::new(Points(720.), Points(320.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("TOC Repeat 2")?;
        app.wait_for("id:markdown-heading-安装指南")?;

        // Link parity: underline, link accessibility role, and contrast across themes.
        let link_style = app.screen().span_style("TOC Repeat 2")?;
        assert!(link_style.decoration.underline);
        let a11y = app.screen().accessibility(Some("TOC Repeat 2"))?;
        assert_eq!(
            a11y.and_then(|node| node.role),
            Some(AccessibilityRole::Link)
        );

        let viewport = app.screen().layout("id:markdown-preview")?.unwrap().bounds;
        let second_before = app
            .screen()
            .layout("id:markdown-heading-repeat-1")?
            .unwrap()
            .bounds;
        assert!(
            second_before.top() > viewport.bottom(),
            "second repeat should start off-screen: {second_before:?} vs {viewport:?}"
        );

        app.press("TOC Missing")?;
        app.wait_until(
            "show missing anchor notice",
            std::time::Duration::from_secs(1),
            |screen| screen.shows("#does-not-exist: Heading anchor not found."),
        )?;

        app.press("TOC Empty")?;
        app.wait_until(
            "show missing notice for empty fragment",
            std::time::Duration::from_secs(1),
            |screen| screen.shows("#: Heading anchor not found."),
        )?;

        app.press("TOC Repeat 2")?;
        app.wait_until(
            "scroll second duplicate heading into view",
            std::time::Duration::from_secs(2),
            |screen| {
                let Some(vp) = screen.layout("id:markdown-preview").ok().flatten() else {
                    return false;
                };
                let Some(first) = screen.layout("id:markdown-heading-repeat").ok().flatten() else {
                    return false;
                };
                let Some(second) = screen.layout("id:markdown-heading-repeat-1").ok().flatten()
                else {
                    return false;
                };
                first.bounds.bottom() <= vp.bounds.top() + px(1.)
                    && second.bounds.top() >= vp.bounds.top() - px(1.)
                    && second.bounds.top() < vp.bounds.bottom()
            },
        )?;

        app.scroll("id:markdown-preview", px(-10_000.))?;
        app.wait_until(
            "scroll back to top where CJK link is visible",
            std::time::Duration::from_secs(2),
            |screen| {
                let Some(vp) = screen.layout("id:markdown-preview").ok().flatten() else {
                    return false;
                };
                let Some(link) = screen.layout("TOC CJK Encoded").ok().flatten() else {
                    return false;
                };
                link.bounds.top() >= vp.bounds.top() - px(1.)
                    && link.bounds.bottom() <= vp.bounds.bottom() + px(1.)
            },
        )?;

        app.press("TOC CJK Encoded")?;
        app.wait_until(
            "scroll unicode percent-encoded anchor into view",
            std::time::Duration::from_secs(2),
            |screen| {
                let Some(vp) = screen.layout("id:markdown-preview").ok().flatten() else {
                    return false;
                };
                let Some(cjk) = screen.layout("id:markdown-heading-安装指南").ok().flatten()
                else {
                    return false;
                };
                cjk.bounds.top() >= vp.bounds.top() - px(1.)
                    && cjk.bounds.top() < vp.bounds.bottom()
            },
        )
    }

    struct DiskReadProjectService(Arc<dyn open_deveco_core::ProjectService>);

    impl open_deveco_core::ProjectService for DiskReadProjectService {
        fn name(&self) -> &'static str {
            "markdown-disk-test"
        }
        fn detect_project(
            &self,
            workspace_root: &Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            self.0.detect_project(workspace_root)
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            self.0.list_recent_projects()
        }
        fn save_recent_project(
            &self,
            project: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            self.0.save_recent_project(project)
        }
        fn load_watches(&self, root: &Path) -> open_deveco_core::CoreResult<Vec<String>> {
            self.0.load_watches(root)
        }
        fn save_watches(
            &self,
            root: &Path,
            watches: &[String],
        ) -> open_deveco_core::CoreResult<()> {
            self.0.save_watches(root, watches)
        }
        fn list_project_files(
            &self,
            workspace_root: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            self.0.list_project_files(workspace_root)
        }
        fn read_project_file(&self, path: &Path) -> open_deveco_core::CoreResult<String> {
            std::fs::read_to_string(path)
                .map_err(|err| open_deveco_core::CoreError::Internal(err.to_string()))
        }
        fn write_project_file(
            &self,
            path: &Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<()> {
            self.0.write_project_file(path, content)
        }
        fn rename_project_file(&self, from: &Path, to: &Path) -> open_deveco_core::CoreResult<()> {
            self.0.rename_project_file(from, to)
        }
        fn create_project_entry(
            &self,
            root: &Path,
            path: &Path,
            is_dir: bool,
        ) -> open_deveco_core::CoreResult<()> {
            self.0.create_project_entry(root, path, is_dir)
        }
        fn delete_project_entry(
            &self,
            root: &Path,
            path: &Path,
        ) -> open_deveco_core::CoreResult<()> {
            self.0.delete_project_entry(root, path)
        }
        fn index_resources(
            &self,
            root: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            self.0.index_resources(root)
        }
        fn extract_outline(
            &self,
            path: &Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            self.0.extract_outline(path, content)
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            self.0.load_toolchain_settings()
        }
        fn load_layouts(
            &self,
        ) -> open_deveco_core::CoreResult<Option<open_deveco_core::LayoutSettings>> {
            self.0.load_layouts()
        }
        fn save_layouts(
            &self,
            settings: &open_deveco_core::LayoutSettings,
        ) -> open_deveco_core::CoreResult<Option<open_deveco_core::LayoutSettings>> {
            self.0.save_layouts(settings)
        }
        fn save_preferences(
            &self,
            prefs: &open_deveco_core::IdePreferences,
        ) -> open_deveco_core::CoreResult<()> {
            self.0.save_preferences(prefs)
        }
        fn load_bookmarks(
            &self,
            root: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::Bookmark>> {
            self.0.load_bookmarks(root)
        }
        fn save_bookmarks(
            &self,
            root: &Path,
            bookmarks: &[open_deveco_core::Bookmark],
        ) -> open_deveco_core::CoreResult<()> {
            self.0.save_bookmarks(root, bookmarks)
        }
        fn save_toolchain_settings(
            &self,
            settings: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            self.0.save_toolchain_settings(settings)
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            self.0.load_ui_locale()
        }
        fn save_ui_locale(&self, locale: Option<&str>) -> open_deveco_core::CoreResult<()> {
            self.0.save_ui_locale(locale)
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            self.0.load_log_level()
        }
        fn save_log_level(
            &self,
            level: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            self.0.save_log_level(level)
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            self.0.detect_toolchain_settings()
        }
        fn watch_workspace(&self, root: &Path) -> open_deveco_core::CoreResult<()> {
            self.0.watch_workspace(root)
        }
        fn watch_folders(&self, folders: &[PathBuf]) -> open_deveco_core::CoreResult<()> {
            self.0.watch_folders(folders)
        }
        fn take_workspace_changed(&self) -> bool {
            self.0.take_workspace_changed()
        }
        fn resolve_resource(
            &self,
            root: &Path,
            key: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            self.0.resolve_resource(root, key)
        }
    }

    struct RestoreAppServices(open_deveco_core::AppServices);

    impl Drop for RestoreAppServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    static CROSS_FILE_FIXTURE: std::sync::Mutex<Option<(PathBuf, PathBuf)>> =
        std::sync::Mutex::new(None);

    #[component]
    fn CrossFileMarkdownHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let (root, readme) = CROSS_FILE_FIXTURE
            .lock()
            .unwrap()
            .clone()
            .expect("cross-file fixture initialized");
        store::seed_project_root(root);
        store::open_diagnostic_location(readme, 1, 1);
        view()
            .w(Points(900.))
            .h(Points(420.))
            .flex_col()
            .child(
                view()
                    .flex_1()
                    .w_full()
                    .min_h(px(0.))
                    .child(crate::editor::editor_pane()),
            )
            .child(
                view()
                    .flex_row()
                    .gap_4()
                    .child(
                        text(|| {
                            store::active_file_path()
                                .and_then(|p| {
                                    p.file_name().map(|n| n.to_string_lossy().into_owned())
                                })
                                .unwrap_or_default()
                        })
                        .test_id("md-active-file"),
                    )
                    .child(
                        text(|| format!("line:{}", store::editor_cursor_pos().0))
                            .test_id("md-cursor-line"),
                    )
                    .child(text(store::status_message).test_id("md-status")),
            )
    }

    #[test]
    fn markdown_cross_file_links_open_at_heading_anchor_and_enforce_boundaries()
    -> Result<(), String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let root = open_deveco_core::path::canonicalize_clean(dir.path()).unwrap();
        let docs = root.join("docs");
        std::fs::create_dir_all(&docs).map_err(|e| e.to_string())?;
        let readme = root.join("README.md");
        let guide = docs.join("guide.md");
        let outside = root
            .parent()
            .unwrap()
            .join(format!("open-deveco-outside-{}.md", std::process::id()));
        std::fs::write(&outside, "# Secret\n\nOutside workspace.\n").map_err(|e| e.to_string())?;
        struct CleanupOutside(PathBuf);
        impl Drop for CleanupOutside {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let _cleanup_outside = CleanupOutside(outside.clone());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("escape.md"))
                .map_err(|e| e.to_string())?;
        }

        let mut guide_text = String::from(
            "# Guide Home\n\n- [Self Unicode](guide.md#%E5%AE%89%E8%A3%85%E7%BB%93%E6%9D%9F)\n\n",
        );
        for i in 1..=35 {
            guide_text.push_str(&format!("Guide filler block {i}.\n\n"));
        }
        let target_line = guide_text.bytes().filter(|&b| b == b'\n').count() + 1;
        guide_text.push_str("## Target Section\n\nReached target section body.\n\n");
        for i in 36..=58 {
            guide_text.push_str(&format!("Trailing filler block {i}.\n\n"));
        }
        let cjk_line = guide_text.bytes().filter(|&b| b == b'\n').count() + 1;
        guide_text.push_str("## 安装结束\n\n最终说明。\n");
        std::fs::write(&guide, &guide_text).map_err(|e| e.to_string())?;

        let readme_text = format!(
            "# Project Home\n\n\
            - [Open Escaped](../{}#secret)\n\
            - [Open Symlink](escape.md#secret)\n\
            - [Cross Missing](docs/guide.md#nonexistent)\n\
            - [Cross Guide](docs/guide.md#target-section)\n\n\
            ## README Tail\n\nDone.\n",
            outside.file_name().unwrap().to_string_lossy()
        );
        std::fs::write(&readme, &readme_text).map_err(|e| e.to_string())?;

        let original = app_services();
        let _restore = RestoreAppServices(original.clone());
        let mut services = original.clone();
        services.project = Arc::new(DiskReadProjectService(original.project.clone()));
        crate::services::set_app_services(services);
        *CROSS_FILE_FIXTURE.lock().unwrap() = Some((root.clone(), readme.clone()));

        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<CrossFileMarkdownHarness>());
        config.viewport = nsh_engine::Size::new(Points(900.), Points(420.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Cross Guide")?;

        let blocked_label = "Only local files within this project folder are allowed.";
        app.press("Open Escaped")?;
        app.wait_until(
            "reject traversal link outside project root",
            std::time::Duration::from_secs(1),
            |screen| screen.shows(blocked_label) && screen.shows("README.md"),
        )?;

        #[cfg(unix)]
        {
            app.press("Open Symlink")?;
            app.wait_until(
                "reject symlink escaping project root",
                std::time::Duration::from_secs(1),
                |screen| {
                    screen.shows(
                        "escape.md#secret: Only local files within this project folder are allowed.",
                    ) && screen.shows("README.md")
                },
            )?;
        }

        app.press("Cross Missing")?;
        app.wait_until(
            "report missing cross-file heading anchor without leaving file",
            std::time::Duration::from_secs(2),
            |screen| {
                screen.shows("docs/guide.md#nonexistent: Heading anchor not found.")
                    && screen.shows("README.md")
            },
        )?;

        app.press("Cross Guide")?;
        let expected_cursor = format!("line:{target_line}");
        app.wait_until(
            "open guide.md at heading line and scroll preview to anchor",
            std::time::Duration::from_secs(3),
            |screen| {
                if !screen.shows("guide.md") || !screen.shows(&expected_cursor) {
                    return false;
                }
                let Some(vp) = screen.layout("id:markdown-preview").ok().flatten() else {
                    return false;
                };
                let Some(heading) = screen
                    .layout("id:markdown-heading-target-section")
                    .ok()
                    .flatten()
                else {
                    return false;
                };
                heading.bounds.top() >= vp.bounds.top() - px(1.)
                    && heading.bounds.top() < vp.bounds.bottom()
            },
        )?;

        // Confirm code_editor_pane's delayed _jump_poll does not override the revealed heading.
        app.next_change(std::time::Duration::from_millis(160))?;
        let vp = app.screen().layout("id:markdown-preview")?.unwrap().bounds;
        let heading = app
            .screen()
            .layout("id:markdown-heading-target-section")?
            .unwrap()
            .bounds;
        assert!(
            heading.top() >= vp.top() - px(1.) && heading.top() < vp.bottom(),
            "preview drifted off anchor after split editor jump: {heading:?} vs {vp:?}"
        );

        // Self-file explicit filename with percent-encoded CJK fragment on already-open guide.md.
        app.scroll("id:markdown-preview", px(-10_000.))?;
        app.wait_until(
            "scroll guide.md preview back to top link",
            std::time::Duration::from_secs(5),
            |screen| {
                let Some(vp) = screen.layout("id:markdown-preview").ok().flatten() else {
                    return false;
                };
                let Some(link) = screen.layout("Self Unicode").ok().flatten() else {
                    return false;
                };
                link.bounds.top() >= vp.bounds.top() - px(1.)
                    && link.bounds.bottom() <= vp.bounds.bottom() + px(1.)
            },
        )?;
        app.press("Self Unicode")?;
        app.wait_until(
            "scroll to percent-encoded unicode heading via self-file link",
            std::time::Duration::from_secs(4),
            |screen| {
                let Some(vp) = screen.layout("id:markdown-preview").ok().flatten() else {
                    return false;
                };
                let Some(cjk) = screen.layout("id:markdown-heading-安装结束").ok().flatten()
                else {
                    return false;
                };
                cjk.bounds.top() >= vp.bounds.top() - px(1.)
                    && cjk.bounds.top() < vp.bounds.bottom()
            },
        )?;
        assert!(cjk_line > target_line);
        Ok(())
    }

    static NESTED_LINK_FIXTURE: std::sync::Mutex<Option<(PathBuf, PathBuf)>> =
        std::sync::Mutex::new(None);

    #[component]
    fn NestedLinkMarkdownHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        assert_ne!(crate::theme::link().light, theme().card.light);
        assert_ne!(crate::theme::link().dark, theme().card.dark);
        assert_ne!(crate::theme::link().light, theme().muted.light);
        assert_ne!(crate::theme::link().dark, theme().muted.dark);
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let (root, readme) = NESTED_LINK_FIXTURE
            .lock()
            .unwrap()
            .clone()
            .expect("nested link fixture initialized");
        let reopen_readme = readme.clone();
        store::seed_project_root(root);
        store::open_diagnostic_location(readme, 1, 1);
        view()
            .w(Points(920.))
            .h(Points(520.))
            .flex_col()
            .child(
                view()
                    .flex_1()
                    .w_full()
                    .min_h(px(0.))
                    .child(crate::editor::editor_pane()),
            )
            .child(
                view()
                    .flex_row()
                    .gap_4()
                    .child(
                        crate::controls::secondary_button("Reopen README", move || {
                            store::open_diagnostic_location(reopen_readme.clone(), 1, 1);
                        })
                        .test_id("nested-reopen-readme"),
                    )
                    .child(
                        text(|| {
                            store::active_file_path()
                                .and_then(|p| {
                                    p.file_name().map(|n| n.to_string_lossy().into_owned())
                                })
                                .unwrap_or_default()
                        })
                        .test_id("nested-active-file"),
                    )
                    .child(
                        text(|| format!("line:{}", store::editor_cursor_pos().0))
                            .test_id("nested-cursor-line"),
                    )
                    .child(text(store::status_message).test_id("nested-status")),
            )
    }

    #[test]
    fn nested_markdown_links_open_target_across_paragraphs_styles_headings_and_tables()
    -> Result<(), String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let root = open_deveco_core::path::canonicalize_clean(dir.path()).unwrap();
        let docs = root.join("docs");
        std::fs::create_dir_all(&docs).map_err(|e| e.to_string())?;
        let readme = root.join("README.md");
        let guide = docs.join("guide.md");
        let outside = root
            .parent()
            .unwrap()
            .join(format!("open-deveco-nested-out-{}.md", std::process::id()));
        std::fs::write(&outside, "# Outside\n\nSecret.\n").map_err(|e| e.to_string())?;
        struct CleanupOutside(PathBuf);
        impl Drop for CleanupOutside {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let _cleanup = CleanupOutside(outside.clone());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("escape.md"))
                .map_err(|e| e.to_string())?;
        }

        let mut guide_text = String::from("# Guide Home\n\nIntro paragraph.\n\n");
        for i in 1..=36 {
            guide_text.push_str(&format!("Guide filler block {i}.\n\n"));
        }
        let target_line = guide_text.bytes().filter(|&b| b == b'\n').count() + 1;
        guide_text.push_str("## Target Section\n\nTarget body.\n");
        std::fs::write(&guide, &guide_text).map_err(|e| e.to_string())?;

        let outside_name = outside.file_name().unwrap().to_string_lossy();
        let symlink_cell = if cfg!(unix) {
            "~~[Blocked Symlink](escape.md#secret)~~".to_owned()
        } else {
            format!("~~[Blocked Symlink](../{outside_name}#secret)~~")
        };
        let readme_text = format!(
            "Paragraph [Guide](docs/guide.md#target-section).\n\n\
            Bold **[Guide](docs/guide.md#target-section)** and *~~[Guide](docs/guide.md#target-section)~~*.\n\n\
            Formatted [**BoldSpan** *ItalicSpan*](docs/guide.md#target-section).\n\n\
            ## Header [Guide](docs/guide.md#target-section)\n\n\
            | [Guide](docs/guide.md#target-section) | Scope |\n\
            | --- | --- |\n\
            | Cell | **[Guide](docs/guide.md#target-section)** |\n\
            | **[Blocked Bold](../{outside_name}#secret)** | {symlink_cell} |\n"
        );
        std::fs::write(&readme, &readme_text).map_err(|e| e.to_string())?;

        let original = app_services();
        let _restore = RestoreAppServices(original.clone());
        let mut services = original.clone();
        services.project = Arc::new(DiskReadProjectService(original.project.clone()));
        crate::services::set_app_services(services);
        *NESTED_LINK_FIXTURE.lock().unwrap() = Some((root, readme));

        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            NestedLinkMarkdownHarness,
        >());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(Points(920.), Points(520.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:markdown-heading-header-guide")?;
        app.wait_for("id:markdown-preview >> role:link[Guide] >> nth=5")?;

        // Check typography, decoration, and Link accessibility role on each nested style.
        let para_style = app
            .screen()
            .span_style("id:markdown-preview >> text:Guide >> nth=0")?;
        assert!(para_style.decoration.underline);
        assert_eq!(para_style.font_weight, 400);

        let bold_style = app
            .screen()
            .span_style("id:markdown-preview >> text:Guide >> nth=1")?;
        assert!(bold_style.decoration.underline);
        assert_eq!(bold_style.font_weight, 700);

        let strike_italic_style = app
            .screen()
            .span_style("id:markdown-preview >> text:Guide >> nth=2")?;
        assert!(strike_italic_style.decoration.underline);
        assert!(strike_italic_style.decoration.line_through);
        assert!(strike_italic_style.italic);

        let heading_style = app
            .screen()
            .span_style("id:markdown-heading-header-guide >> text:Guide")?;
        assert!(heading_style.decoration.underline);
        assert_eq!(heading_style.font_weight, 700);
        assert!(heading_style.font_size.0 > 16.);

        let table_header_style = app
            .screen()
            .span_style("id:markdown-preview >> text:Guide >> nth=4")?;
        assert!(table_header_style.decoration.underline);
        assert_eq!(table_header_style.font_weight, 600);

        let table_bold_style = app
            .screen()
            .span_style("id:markdown-preview >> text:Guide >> nth=5")?;
        assert!(table_bold_style.decoration.underline);
        assert_eq!(table_bold_style.font_weight, 700);

        let rich_bold = app
            .screen()
            .span_style("id:markdown-preview >> text:BoldSpan")?;
        let rich_italic = app
            .screen()
            .span_style("id:markdown-preview >> text:ItalicSpan")?;
        assert!(rich_bold.decoration.underline);
        assert_eq!(rich_bold.font_weight, 700);
        assert!(rich_italic.decoration.underline);
        assert!(rich_italic.italic);

        for selector in [
            "id:markdown-preview >> role:link[Guide] >> nth=0",
            "id:markdown-preview >> role:link[Guide] >> nth=1",
            "id:markdown-preview >> role:link[Guide] >> nth=2",
            "id:markdown-heading-header-guide >> role:link[Guide]",
            "id:markdown-preview >> role:link[Guide] >> nth=4",
            "id:markdown-preview >> role:link[Guide] >> nth=5",
            "id:markdown-preview >> role:link[BoldSpan ItalicSpan]",
        ] {
            let a11y = app.screen().accessibility(Some(selector))?;
            assert_eq!(
                a11y.and_then(|node| node.role),
                Some(AccessibilityRole::Link),
                "expected Link role for {selector}"
            );
        }

        // Verify workspace containment still blocks escaped/symlink paths inside bold & table cells.
        let blocked_label = "Only local files within this project folder are allowed.";
        app.press("id:markdown-preview >> role:link[Blocked Bold]")?;
        app.wait_until(
            "block escaped link inside bold text",
            std::time::Duration::from_secs(1),
            |screen| screen.shows(blocked_label) && screen.shows("README.md"),
        )?;

        app.press("id:markdown-preview >> role:link[Blocked Symlink]")?;
        app.wait_until(
            "block escaped link inside strikethrough table cell",
            std::time::Duration::from_secs(1),
            |screen| screen.shows("Blocked Symlink") && screen.shows("README.md"),
        )?;

        // Click every single nested instance of the exact same target and verify arrival at target-section.
        let expected_cursor = format!("line:{target_line}");
        for link_selector in [
            "id:markdown-preview >> role:link[Guide] >> nth=0",
            "id:markdown-preview >> role:link[Guide] >> nth=1",
            "id:markdown-preview >> role:link[Guide] >> nth=2",
            "id:markdown-heading-header-guide >> role:link[Guide]",
            "id:markdown-preview >> role:link[Guide] >> nth=4",
            "id:markdown-preview >> role:link[Guide] >> nth=5",
            "id:markdown-preview >> role:link[BoldSpan ItalicSpan]",
        ] {
            app.press(link_selector)?;
            app.wait_until(
                &format!("navigate via {link_selector}"),
                std::time::Duration::from_secs(3),
                |screen| {
                    if !screen.shows("guide.md") || !screen.shows(&expected_cursor) {
                        return false;
                    }
                    let Some(vp) = screen.layout("id:markdown-preview").ok().flatten() else {
                        return false;
                    };
                    let Some(heading) = screen
                        .layout("id:markdown-heading-target-section")
                        .ok()
                        .flatten()
                    else {
                        return false;
                    };
                    heading.bounds.top() >= vp.bounds.top() - px(1.)
                        && heading.bounds.top() < vp.bounds.bottom()
                },
            )?;
            app.press("id:nested-reopen-readme")?;
            app.wait_until(
                "return to README preview",
                std::time::Duration::from_secs(2),
                |screen| {
                    screen.shows("README.md")
                        && screen
                            .layout("id:markdown-heading-header-guide")
                            .ok()
                            .flatten()
                            .is_some()
                },
            )?;
        }
        Ok(())
    }

    static NESTED_KB_FIXTURE: std::sync::Mutex<Option<(PathBuf, PathBuf)>> =
        std::sync::Mutex::new(None);

    #[component]
    fn KeyboardNestedLinksHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        nsh_core::element::set_color_scheme(Appearance::Dark);
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let (root, readme) = NESTED_KB_FIXTURE
            .lock()
            .unwrap()
            .clone()
            .expect("keyboard nested fixture initialized");
        store::seed_project_root(root);
        store::open_diagnostic_location(readme.clone(), 1, 1);
        let sync = ScrollSync::new(false, signal(PreviewMode::Preview));
        view()
            .w(Points(760.))
            .h(Points(340.))
            .flex_col()
            .child(markdown_preview_view(readme, false, sync))
            .child(
                view()
                    .flex_row()
                    .gap_4()
                    .child(
                        text(|| {
                            store::active_file_path()
                                .and_then(|p| {
                                    p.file_name().map(|n| n.to_string_lossy().into_owned())
                                })
                                .unwrap_or_default()
                        })
                        .test_id("kb-active-file"),
                    )
                    .child(
                        text(|| format!("line:{}", store::editor_cursor_pos().0))
                            .test_id("kb-cursor-line"),
                    )
                    .child(text(store::status_message).test_id("kb-status")),
            )
    }

    #[test]
    fn nested_markdown_links_activate_via_keyboard_tab_in_dark_theme() -> Result<(), String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let root = open_deveco_core::path::canonicalize_clean(dir.path()).unwrap();
        let docs = root.join("docs");
        std::fs::create_dir_all(&docs).map_err(|e| e.to_string())?;
        let readme = root.join("README.md");
        let guide = docs.join("guide.md");
        std::fs::write(&guide, "# Guide\n\n## Dark Target\n\nDone.\n")
            .map_err(|e| e.to_string())?;

        let mut doc = String::from(
            "Paragraph [Para Anchor](#sec-para)\n\n\
            Nested ***~~[Styled Anchor](#sec-styled)~~***\n\n\
            ## Heading [Heading Anchor](#sec-head)\n\n\
            | Col | Link |\n\
            | --- | --- |\n\
            | Table | **[Table Anchor](#sec-table)** |\n\
            | Cross | **[Dark Cross](docs/guide.md#dark-target)** |\n\n",
        );
        for (slug, title) in [
            ("sec-para", "Sec Para"),
            ("sec-styled", "Sec Styled"),
            ("sec-head", "Sec Head"),
            ("sec-table", "Sec Table"),
        ] {
            for i in 1..=22 {
                doc.push_str(&format!("Filler {slug} {i}.\n\n"));
            }
            doc.push_str(&format!("## {title}\n\nTarget body {slug}.\n\n"));
        }
        std::fs::write(&readme, &doc).map_err(|e| e.to_string())?;

        let original = app_services();
        let _restore = RestoreAppServices(original.clone());
        let mut services = original.clone();
        services.project = Arc::new(DiskReadProjectService(original.project.clone()));
        crate::services::set_app_services(services);
        *NESTED_KB_FIXTURE.lock().unwrap() = Some((root, readme));

        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            KeyboardNestedLinksHarness,
        >());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(Points(760.), Points(340.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Dark Cross")?;
        app.wait_for("id:markdown-heading-sec-table")?;

        for (index, (label, target_heading, key)) in [
            ("Para Anchor", "id:markdown-heading-sec-para", "enter"),
            ("Styled Anchor", "id:markdown-heading-sec-styled", "enter"),
            ("Heading Anchor", "id:markdown-heading-sec-head", "enter"),
            ("Table Anchor", "id:markdown-heading-sec-table", "space"),
        ]
        .into_iter()
        .enumerate()
        {
            if index > 0 {
                app.scroll("id:markdown-preview", px(-10_000.))?;
                app.wait_until(
                    &format!("scroll back to top before focusing {label}"),
                    std::time::Duration::from_secs(2),
                    |screen| {
                        let Some(vp) = screen.layout("id:markdown-preview").ok().flatten() else {
                            return false;
                        };
                        let Some(link) = screen.layout(label).ok().flatten() else {
                            return false;
                        };
                        link.bounds.top() >= vp.bounds.top() - px(1.)
                            && link.bounds.bottom() <= vp.bounds.bottom() + px(1.)
                    },
                )?;
            }
            app.press_key("tab")?;
            app.press_key(key)?;
            app.wait_until(
                &format!("keyboard {key} activates {label} -> {target_heading}"),
                std::time::Duration::from_secs(2),
                |screen| {
                    let Some(vp) = screen.layout("id:markdown-preview").ok().flatten() else {
                        return false;
                    };
                    let Some(heading) = screen.layout(target_heading).ok().flatten() else {
                        return false;
                    };
                    heading.bounds.top() >= vp.bounds.top() - px(1.)
                        && heading.bounds.top() < vp.bounds.bottom()
                },
            )?;
        }

        // Fifth Tab reaches Dark Cross in the table body and Enter opens guide.md#dark-target.
        app.scroll("id:markdown-preview", px(-10_000.))?;
        app.wait_until(
            "scroll back to top before focusing Dark Cross",
            std::time::Duration::from_secs(2),
            |screen| {
                let Some(vp) = screen.layout("id:markdown-preview").ok().flatten() else {
                    return false;
                };
                let Some(link) = screen.layout("Dark Cross").ok().flatten() else {
                    return false;
                };
                link.bounds.top() >= vp.bounds.top() - px(1.)
                    && link.bounds.bottom() <= vp.bounds.bottom() + px(1.)
            },
        )?;
        app.press_key("tab")?;
        app.press_key("enter")?;
        app.wait_until(
            "keyboard Enter on table cell link opens guide.md at target heading line",
            std::time::Duration::from_secs(3),
            |screen| screen.shows("guide.md") && screen.shows("line:3"),
        )
    }
}
