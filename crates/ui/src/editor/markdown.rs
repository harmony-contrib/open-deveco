//! Safe Markdown live preview rendered with native NSH elements from an
//! `mdast` tree (`markdown::to_mdast`). Never executes HTML or scripts, and
//! restricts relative images and local links to the owning workspace folder.
mod assets;
mod scroll;
use crate::{
    controls::scope_chip, editor::CodeViewTypography, i18n::tr, services::app_services, store,
};
use assets::{inline_image, open_link};
use markdown::{ParseOptions, mdast::Node, to_mdast};
use nsh_base::theme;
use nsh_core::{LineHeight, prelude::*};
pub(super) use scroll::ScrollSync;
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
                .italic()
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
                        .font_family("monospace")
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
            Node::Image(img) => inline_image(base_file, img),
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

fn code_language(hint: &str) -> SharedString {
    let hint = hint.trim().to_ascii_lowercase();
    match hint.as_str() {
        "" | "txt" | "text" => "plaintext".into(),
        "c++" => "cpp".into(),
        "shell" => "bash".into(),
        "ets" => "arkts".into(),
        "ts" => "typescript".into(),
        "js" => "javascript".into(),
        _ => app_services()
            .syntax
            .language_for_path(Path::new(&format!("snippet.{hint}")))
            .map(SharedString::from)
            .unwrap_or_else(|| hint.into()),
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

pub(super) fn markdown_preview_view(
    path: PathBuf,
    split: impl Into<crate::store::GroupId>,
    sync: ScrollSync,
) -> impl IntoElement {
    let split = split.into();
    let content_h = signal(0f32);
    let view_h = signal(0f32);
    effect(move || {
        sync.preview_resized(content_h.get() - view_h.get());
    });
    let content = computed(move || store::pane_content(split));
    let document = signal_with(None::<Result<Arc<Node>, String>>, SignalEquals::Never);
    effect(move || {
        // A new buffer revision disposes the previous effect and its task.
        // Keep the old rendered document until the new tree is ready.
        let value = content.get();
        spawn(async move {
            let result = blocking(move || {
                let mut opts = ParseOptions::gfm();
                opts.constructs.frontmatter = true;
                to_mdast(&store::format::display(value), &opts)
                    .map(Arc::new)
                    .map_err(|e| e.to_string())
            })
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
                    Some(Ok(node)) => match node.as_ref() {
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
                                        .child(render_block(c, &path, 0))
                                }))
                                .into_element()
                        }
                        other => render_block(other, &path, 0),
                    },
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
}
