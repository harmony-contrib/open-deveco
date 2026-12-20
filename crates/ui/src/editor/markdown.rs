//! Safe Markdown live preview rendered with native NSH elements from an
//! `mdast` tree (`markdown::to_mdast`). Never executes HTML or scripts, and
//! restricts relative images and local links to the active project root.
use crate::{
    controls::{lucide_icon, scope_chip},
    i18n::tr,
    icons::Lucide,
    services::app_services,
    store,
};
use markdown::{ParseOptions, mdast::Node, to_mdast};
use nsh_base::theme;
use nsh_core::{LineHeight, element::ImageSrc, prelude::*};
use std::{
    path::{Component, Path, PathBuf},
    sync::Arc,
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

/// Resolve a relative Markdown path strictly inside `project_root`.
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
    if trimmed.is_empty()
        || trimmed.contains("://")
        || trimmed.starts_with("data:")
        || trimmed.starts_with("mailto:")
    {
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
                if !normalized.pop() {
                    return None;
                }
            }
            Component::Normal(seg) => normalized.push(seg),
            _ => return None,
        }
    }
    let root_norm = project_root
        .canonicalize()
        .unwrap_or_else(|_| project_root.to_path_buf());
    let cand_norm = normalized
        .canonicalize()
        .unwrap_or_else(|_| normalized.clone());
    cand_norm.starts_with(&root_norm).then_some(normalized)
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

fn open_link(base_file: &Path, url: &str) {
    let trimmed = url.trim();
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("mailto:")
    {
        drop(nsh_core::element::open_url(trimmed.to_owned()));
        return;
    }
    let root = store::current_project_root();
    if let Some(target) = resolve_project_path(base_file, &root, trimmed)
        && target.is_file()
    {
        store::open_diagnostic_location(target, 1, 1);
    }
}

fn render_inline(children: &[Node], base_file: &Path) -> AnyElement {
    let mut has_rich = false;
    for child in children {
        if matches!(
            child,
            Node::InlineCode(_)
                | Node::Link(_)
                | Node::Image(_)
                | Node::Strong(_)
                | Node::Emphasis(_)
                | Node::Delete(_)
        ) {
            has_rich = true;
            break;
        }
    }
    if !has_rich {
        let mut combined = String::new();
        for c in children {
            collect_text(c, &mut combined);
        }
        return text(combined)
            .w_full()
            .text_size(px(13.5))
            .line_height(LineHeight::Normal)
            .text_color(|| theme().foreground)
            .into_element();
    }
    let mut flow = view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1();
    for child in children {
        let elem = match child {
            Node::Text(t) => text(t.value.clone())
                .text_size(px(13.5))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().foreground)
                .into_element(),
            Node::Strong(_) => text(plain_text(child))
                .text_size(px(13.5))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::BOLD)
                .text_color(|| theme().foreground)
                .into_element(),
            Node::Emphasis(_) => text(plain_text(child))
                .text_size(px(13.5))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().foreground)
                .into_element(),
            Node::Delete(_) => text(plain_text(child))
                .text_size(px(13.5))
                .line_height(LineHeight::Normal)
                .line_through()
                .text_color(|| theme().muted_foreground)
                .into_element(),
            Node::InlineCode(c) => view()
                .px_1()
                .rounded(px(3.))
                .bg(|| theme().muted)
                .child(
                    text(c.value.clone())
                        .text_size(px(12.5))
                        .text_color(crate::theme::link),
                )
                .into_element(),
            Node::Link(link) => {
                let label = plain_text(child);
                let url = link.url.clone();
                let base = base_file.to_path_buf();
                text(if label.is_empty() { url.clone() } else { label })
                    .text_size(px(13.5))
                    .underline()
                    .text_color(crate::theme::link)
                    .on_press(move || open_link(&base, &url))
                    .into_element()
            }
            Node::Image(img) => {
                let root = store::current_project_root();
                if let Some(resolved) = resolve_project_path(base_file, &root, &img.url)
                    && let Ok(bytes) = std::fs::read(&resolved)
                {
                    use base64::{Engine as _, engine::general_purpose::STANDARD};
                    let mime = match resolved
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|s| s.to_ascii_lowercase())
                        .as_deref()
                    {
                        Some("jpg" | "jpeg") => "image/jpeg",
                        Some("gif") => "image/gif",
                        Some("webp") => "image/webp",
                        Some("svg") => "image/svg+xml",
                        _ => "image/png",
                    };
                    let uri = format!("data:{mime};base64,{}", STANDARD.encode(bytes));
                    image(ImageSrc::from(SharedString::from(uri)))
                        .max_w(px(480.))
                        .max_h(px(320.))
                        .object_fit(ResizeMode::Contain)
                        .into_element()
                } else {
                    view()
                        .px_2()
                        .py_1()
                        .rounded(px(4.))
                        .bg(|| theme().muted)
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(lucide_icon(Lucide::FileImage, 13., || {
                            color(theme().muted_foreground)
                        }))
                        .child(
                            text(if img.alt.is_empty() {
                                img.url.clone()
                            } else {
                                img.alt.clone()
                            })
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                        )
                        .into_element()
                }
            }
            Node::Break(_) => view().w_full().h(px(2.)).into_element(),
            _ => text(plain_text(child))
                .text_size(px(13.5))
                .text_color(|| theme().foreground)
                .into_element(),
        };
        flow = flow.child(elem);
    }
    flow.into_element()
}

fn render_code_block(lang: Option<&str>, code: &str) -> AnyElement {
    let syntax = app_services().syntax;
    let _highlighted = lang.and_then(|l| syntax.highlight(l, code).ok());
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
            scroll().horizontal().w_full().child(
                text(code.to_owned())
                    .flex_shrink_0()
                    .text_size(px(12.5))
                    .text_color(|| theme().foreground),
            ),
        )
        .into_element()
}

fn render_block(node: &Node, base_file: &Path, depth: usize) -> AnyElement {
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
            view()
                .w_full()
                .pt_2()
                .pb_1()
                .when(h.depth <= 2, |v| {
                    v.border_b_1().border_color(|| theme().border)
                })
                .child(
                    text(plain_text(node))
                        .w_full()
                        .text_size(px(size))
                        .font_weight(FontWeight::BOLD)
                        .line_height(LineHeight::Normal)
                        .text_color(|| theme().foreground),
                )
                .into_element()
        }
        Node::Paragraph(p) => render_inline(&p.children, base_file),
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
                    .map(|c| render_block(c, base_file, depth + 1)),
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
                                        .map(|c| render_block(c, base_file, depth + 1))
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
                        row_view = row_view.child(
                            view().flex_1().min_w(px(0.)).px_2().py_1().child(
                                text(plain_text(cell))
                                    .text_size(px(12.5))
                                    .when(row_idx == 0, |t| t.font_weight(FontWeight::SEMIBOLD))
                                    .text_color(|| theme().foreground),
                            ),
                        );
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

pub(crate) fn markdown_preview_view(
    path: PathBuf,
    content: Arc<str>,
    scroll_ratio: Signal<f32>,
) -> impl IntoElement {
    let scroller = element_ref();
    let content_h = signal(1f32);
    let view_h = signal(1f32);
    effect(move || {
        let ratio = scroll_ratio.get().clamp(0., 1.);
        let max_scroll = (content_h.get() - view_h.get()).max(0.);
        if max_scroll > 0. {
            scroller.scroll_to(point(px(0.), px(max_scroll * ratio)), false);
        }
    });
    let mut opts = ParseOptions::gfm();
    opts.constructs.frontmatter = true;
    let ast = to_mdast(&content, &opts);
    scroll()
        .test_id("markdown-preview")
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .bg(|| theme().card)
        .element_ref(&scroller)
        .on_layout(move |b: &Bounds<Points>| view_h.set(b.size.height.0))
        .on_scroll(move |e: &nsh_core::element::ScrollEvent| {
            let max_scroll = (e.content_size.height.0 - e.size.height.0).max(0.);
            if max_scroll > 0. {
                let next = (e.offset.y.0 / max_scroll).clamp(0., 1.);
                if (next - scroll_ratio.get_untracked()).abs() > 0.02 {
                    scroll_ratio.set(next);
                }
            }
        })
        .child(
            view()
                .w_full()
                .p_4()
                .gap_2()
                .flex_col()
                .on_layout(move |b: &Bounds<Points>| content_h.set(b.size.height.0))
                .child(match ast {
                    Ok(Node::Root(root)) => view()
                        .w_full()
                        .flex_col()
                        .gap_2()
                        .children(root.children.iter().map(|c| render_block(c, &path, 0)))
                        .into_element(),
                    Ok(other) => render_block(&other, &path, 0),
                    Err(err) => text(err.to_string())
                        .text_size(px(12.))
                        .text_color(|| theme().destructive)
                        .into_element(),
                }),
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
    }
}
