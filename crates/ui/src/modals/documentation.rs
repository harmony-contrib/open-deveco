//! Quick Documentation, Quick Definition, Type Info popups and the pinned
//! Documentation tool window.
use crate::{
    controls::{badge_pill, code, icon_button, popup_key, secondary_button},
    i18n::tr,
    icons::Lucide,
    plugins::EditorTarget,
    store,
};
use nsh_base::{
    text_view::{PartStyle, TextViewLinkPressEvent, TextViewStyles},
    theme,
};
use nsh_core::LineHeight;
use nsh_core::element::StyleRefinement;
use nsh_core::prelude::*;
use open_deveco_core::{DocLink, DocMetadata, DocumentationInfo};
use std::time::Duration;

fn dismiss_quick_doc() {
    store::close_quick_documentation();
    EditorTarget::active().focus_source();
}

fn outside_quick_doc() {
    let pinned = store::quick_doc().with_untracked(|s| s.pinned);
    store::dismiss_quick_documentation_outside();
    if !pinned {
        EditorTarget::active().focus_source();
    }
}

fn dismiss_quick_def() {
    store::close_quick_definition();
    EditorTarget::active().focus_source();
}

fn dismiss_type_info() {
    store::close_type_info();
    EditorTarget::active().focus_source();
}

fn pin_quick_doc_ui() {
    store::pin_quick_doc_to_tool_window();
    EditorTarget::active().focus_source();
}

fn caret_anchor() -> Option<Bounds<Points>> {
    let (_, api) = EditorTarget::active().api()?;
    api.caret_bounds().map(|b| b.page_bounds)
}

/// Shared caret-anchored popup shell with live caret tracking.
fn caret_overlay(placement: Placement, close: fn(), outside: fn()) -> Overlay {
    let anchor = caret_anchor;
    let bounds = signal(anchor().unwrap_or_default());
    let _track = set_interval(Duration::from_millis(40), move || {
        if let Some(next) = anchor()
            && bounds.get_untracked() != next
        {
            bounds.set(next)
        }
    });
    overlay()
        .anchor_bounds(move || bounds.get())
        .align(Align::Start)
        .placement(placement)
        .margin(px(5.))
        .offset(px(4.))
        .on_press_outside(move |_: &Point<Points>| outside())
        .on_cancel(move || {
            close();
            EditorTarget::active().focus_source();
        })
}

pub(crate) fn doc_font_styles(size: f32) -> TextViewStyles {
    let body = || PartStyle(StyleRefinement::default().text_size(px(size)).into());
    let heading = || PartStyle(StyleRefinement::default().text_size(px(size + 2.5)).into());
    let code_style = || {
        PartStyle(
            StyleRefinement::default()
                .text_size(px((size - 1.0).max(9.0)))
                .into(),
        )
    };
    TextViewStyles {
        root: Some(body()),
        paragraph: Some(body()),
        heading: Some(heading()),
        heading1: Some(heading()),
        heading2: Some(heading()),
        heading3: Some(heading()),
        code: Some(code_style()),
        code_block_code: Some(code_style()),
        table_cell: Some(body()),
        ..Default::default()
    }
}

fn doc_badge(
    prefix: &'static str,
    tag: &'static str,
    label: String,
    tint: fn() -> AdaptiveColor,
) -> View {
    view()
        .test_id(&format!("{prefix}.badge.{tag}"))
        .child(badge_pill(SharedString::from(label), tint))
}

pub(crate) fn metadata_badges(prefix: &'static str, metadata: &DocMetadata) -> View {
    let mut row = view().w_full().flex_row().flex_wrap().gap_1();
    if !metadata.since.trim().is_empty() {
        row = row.child(doc_badge(
            prefix,
            "@since",
            format!("@since {}", metadata.since.trim()),
            || theme().ring,
        ));
    }
    if !metadata.syscap.trim().is_empty() {
        row = row.child(doc_badge(
            prefix,
            "@syscap",
            format!("@syscap {}", metadata.syscap.trim()),
            crate::theme::success,
        ));
    }
    if !metadata.permission.trim().is_empty() {
        row = row.child(doc_badge(
            prefix,
            "@permission",
            format!("@permission {}", metadata.permission.trim()),
            crate::theme::warning,
        ));
    }
    if metadata.atomicservice {
        row = row.child(doc_badge(
            prefix,
            "@atomicservice",
            "@atomicservice".into(),
            || theme().ring,
        ));
    }
    if metadata.form {
        row = row.child(doc_badge(prefix, "@form", "@form".into(), || theme().ring));
    }
    if metadata.crossplatform {
        row = row.child(doc_badge(
            prefix,
            "@crossplatform",
            "@crossplatform".into(),
            || theme().ring,
        ));
    }
    if !metadata.deprecated.trim().is_empty() {
        let value = metadata.deprecated.trim();
        let label = if value == "deprecated" || value == "true" {
            "@deprecated".to_owned()
        } else {
            format!("@deprecated {value}")
        };
        row = row.child(doc_badge(prefix, "@deprecated", label, || {
            theme().destructive
        }));
    }
    row
}

pub(crate) fn has_badges(metadata: &DocMetadata) -> bool {
    !metadata.is_empty()
}

pub(crate) fn links_row(
    prefix: &'static str,
    links: Vec<DocLink>,
    on_link: impl Fn(String) + Copy + 'static,
) -> View {
    let mut row = view().w_full().flex_row().flex_wrap().gap_1().pt_1();
    for (index, link) in links.into_iter().enumerate() {
        let target = link.target.clone();
        row = row.child(
            crate::controls::button()
                .test_id(&format!("{prefix}.link.{index}"))
                .on_press(move || on_link(target.clone()))
                .h(px(22.))
                .px_1p5()
                .rounded(px(3.))
                .bg(|| theme().muted)
                .hover(|s| s.bg(|| theme().accent))
                .child(
                    text(SharedString::from(link.label))
                        .text_size(px(12.))
                        .text_color(crate::theme::link),
                ),
        );
    }
    row
}

pub(crate) fn markdown_body(
    test_id: &'static str,
    markdown: String,
    font: i32,
    on_link: impl Fn(String) + 'static,
) -> AnyElement {
    let styles = doc_font_styles(store::doc_font_size(font));
    nsh_base::text_view::text_view()
        .test_id(test_id)
        .markdown(move || Some(SharedString::from(markdown.clone())))
        .selectable(true)
        .styles(styles)
        .on_link_press(move |event: &TextViewLinkPressEvent| {
            on_link(event.url.to_string());
        })
        .render_image(
            |ctx: &nsh_core::element::InContext<
                nsh_base::text_view::Image,
                nsh_base::text_view::TextViewImageContext,
            >| text(ctx.0.alt.clone()),
        )
        .into_element()
}

fn friendly_language(language: &str) -> &'static str {
    match language.trim().to_ascii_lowercase().as_str() {
        "typescript" | "ts" => "typescript",
        "javascript" | "js" => "javascript",
        "json5" | "json" => "json5",
        "cpp" | "c++" => "cpp",
        "cangjie" => "cangjie",
        "rust" => "rust",
        "css" => "css",
        "html" | "hml" => "html",
        _ => "arkts",
    }
}

fn signature_id(prefix: &'static str) -> &'static str {
    match prefix {
        "quick-doc" => "quick-doc.signature",
        "documentation-tool" => "documentation-tool.signature",
        _ => "editor-hover.signature",
    }
}

/// Structured ArkTSDoc body shared by Quick Documentation, hover and the
/// Documentation tool window.
pub(crate) fn doc_body(
    prefix: &'static str,
    info: &DocumentationInfo,
    font: i32,
    on_link: impl Fn(String) + Copy + 'static,
) -> View {
    let structured = !info.signature.trim().is_empty()
        || !info.summary.trim().is_empty()
        || !info.parameters.is_empty()
        || !info.example.trim().is_empty();
    let first_line = info.contents.lines().next().unwrap_or_default().trim();
    let mut body = view().w_full().flex_col().gap_2();
    if !info.title.trim().is_empty() && info.title.trim() != first_line {
        body = body.child(
            text(SharedString::from(info.title.trim().to_owned()))
                .test_id(&format!("{prefix}.title"))
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        );
    }
    if has_badges(&info.metadata) {
        body = body.child(metadata_badges(prefix, &info.metadata));
    }
    if structured {
        if !info.signature.trim().is_empty() {
            body = body.child(
                view()
                    .w_full()
                    .p_2()
                    .rounded(px(4.))
                    .bg(|| theme().muted)
                    .child(
                        text(SharedString::from(info.signature.trim().to_owned()))
                            .test_id(signature_id(prefix))
                            .w_full()
                            .font_family("monospace")
                            .text_size(px(store::doc_font_size(font) - 0.5))
                            .line_height(LineHeight::Normal)
                            .text_color(|| theme().foreground),
                    ),
            );
        }
        if !info.summary.trim().is_empty() {
            body = body.child(markdown_body(
                match prefix {
                    "quick-doc" => "quick-doc.summary",
                    "documentation-tool" => "documentation-tool.summary",
                    _ => "editor-hover.summary",
                },
                info.summary.clone(),
                font,
                on_link,
            ));
        }
        if !info.parameters.is_empty() {
            let mut params = view().w_full().flex_col().gap_1();
            params = params.child(
                text(tr("source.parameters"))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().muted_foreground),
            );
            for parameter in &info.parameters {
                let mut row = view().w_full().flex_row().items_start().gap_2();
                row = row.child(
                    text(SharedString::from(parameter.label.clone()))
                        .font_family("monospace")
                        .text_size(px(store::doc_font_size(font) - 0.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                );
                if let Some(doc) = &parameter.documentation {
                    row = row.child(
                        text(SharedString::from(doc.clone()))
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(store::doc_font_size(font) - 0.5))
                            .text_color(|| theme().foreground),
                    );
                }
                params = params.child(row);
            }
            body = body.child(params);
        }
        if !info.example.trim().is_empty() {
            body = body
                .child(
                    text(tr("source.example"))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().muted_foreground),
                )
                .child(code::code_block(
                    match prefix {
                        "quick-doc" => "quick-doc.example",
                        "documentation-tool" => "documentation-tool.example",
                        _ => "editor-hover.example",
                    },
                    info.example.clone(),
                    friendly_language("arkts"),
                    10,
                ));
        }
    } else if !info.contents.trim().is_empty() {
        body = body.child(markdown_body(
            match prefix {
                "quick-doc" => "quick-doc.body",
                "documentation-tool" => "documentation-tool.body",
                _ => "editor-hover.body",
            },
            info.contents.clone(),
            font,
            on_link,
        ));
    }
    if !info.links.is_empty() {
        let mut links = view().w_full().flex_col().gap_1();
        links = links.child(
            text(tr("source.type_links"))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        );
        links = links.child(links_row(prefix, info.links.clone(), on_link));
        body = body.child(links);
    }
    body
}

fn doc_toolbar_button(
    icon: Lucide,
    key: &'static str,
    active: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    icon_button(icon, tr(key), active, on_press)
}

fn quick_doc_toolbar() -> View {
    let back_enabled = store::quick_doc().with(|s| !s.view.back.is_empty());
    let forward_enabled = store::quick_doc().with(|s| !s.view.forward.is_empty());
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_1()
        .px_2()
        .py_1()
        .border_b_1()
        .border_color(|| theme().border)
        .child(crate::controls::lucide_icon(Lucide::BookOpen, 15., || {
            color(theme().ring)
        }))
        .child(
            text(tr("documentation.quick_documentation"))
                .test_id("quick-doc.heading")
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(view().flex_1())
        .child(
            doc_toolbar_button(
                Lucide::ArrowLeft,
                "documentation.back",
                || false,
                store::quick_doc_back,
            )
            .test_id("quick-doc.back")
            .disabled(move || !back_enabled),
        )
        .child(
            doc_toolbar_button(
                Lucide::ArrowRight,
                "documentation.forward",
                || false,
                store::quick_doc_forward,
            )
            .test_id("quick-doc.forward")
            .disabled(move || !forward_enabled),
        )
        .child(
            doc_toolbar_button(
                Lucide::Pin,
                "documentation.pin",
                || store::quick_doc().with(|s| s.pinned),
                store::toggle_quick_doc_pin,
            )
            .test_id("quick-doc.pin"),
        )
        .child(
            doc_toolbar_button(
                Lucide::PanelRight,
                "documentation.open_in_tool_window",
                || false,
                pin_quick_doc_ui,
            )
            .test_id("quick-doc.open-tool-window"),
        )
        .child(
            doc_toolbar_button(
                Lucide::Minus,
                "documentation.decrease_font",
                || false,
                || store::quick_doc_font(-1),
            )
            .test_id("quick-doc.font-decrease"),
        )
        .child(
            doc_toolbar_button(
                Lucide::RotateCcw,
                "documentation.reset_font",
                || false,
                store::quick_doc_font_reset,
            )
            .test_id("quick-doc.font-reset"),
        )
        .child(
            doc_toolbar_button(
                Lucide::Plus,
                "documentation.increase_font",
                || false,
                || store::quick_doc_font(1),
            )
            .test_id("quick-doc.font-increase"),
        )
        .child(
            doc_toolbar_button(
                Lucide::Copy,
                "context.copy",
                || false,
                || {
                    let value = store::quick_doc().with_untracked(|s| {
                        s.view
                            .current
                            .as_ref()
                            .map(|page| page.info.contents.clone())
                            .unwrap_or_default()
                    });
                    if !value.is_empty() {
                        drop(set_clipboard_text(value));
                    }
                },
            )
            .test_id("quick-doc.copy"),
        )
        .child(
            doc_toolbar_button(Lucide::X, "modals.close", || false, dismiss_quick_doc)
                .test_id("quick-doc.close"),
        )
}

pub(crate) fn quick_doc_popup() -> impl IntoElement {
    crate::modals::dismiss_on_escape(dismiss_quick_doc);
    popup_key("f1", dismiss_quick_doc);
    if apple_keys() {
        popup_key("ctrl+q", dismiss_quick_doc);
    }
    popup_key("left", store::quick_doc_back);
    popup_key("right", store::quick_doc_forward);
    let focus = element_ref();
    if let Some((_, api)) = EditorTarget::active().api() {
        api.blur();
    }
    nsh_core::element::after_render(move || focus.focus());
    caret_overlay(Placement::Bottom, dismiss_quick_doc, outside_quick_doc).child(dynamic(
        move || {
            let Some(page) = store::quick_doc().with(|s| s.view.current.clone()) else {
                return view().into_element();
            };
            let font = store::quick_doc().with(|s| s.view.font);
            let pinned = store::quick_doc().with(|s| s.pinned);
            view()
                .test_id("quick-doc")
                .element_ref(&focus)
                .focusable(true)
                .w(px(540.))
                .max_w(relative(1.))
                .flex_col()
                .rounded(move || theme().radius)
                .bg(|| theme().popover)
                .border_1()
                .border_color(|| theme().border)
                .shadow_lg()
                .child(quick_doc_toolbar())
                .child(scroll().w_full().max_h(px(340.)).min_h(px(0.)).child(
                    view().w_full().p_2p5().child(doc_body(
                        "quick-doc",
                        &page.info,
                        font,
                        store::quick_doc_link,
                    )),
                ))
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .border_t_1()
                        .border_color(|| theme().border)
                        .child(
                            text(move || {
                                if pinned {
                                    tr("documentation.pinned")()
                                } else {
                                    tr("documentation.hint")()
                                }
                            })
                            .flex_1()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground),
                        )
                        .child(
                            secondary_button(
                                tr("documentation.open_definition"),
                                store::quick_doc_open_definition,
                            )
                            .test_id("quick-doc.open-definition"),
                        )
                        .child(
                            secondary_button(
                                tr("documentation.edit_source"),
                                store::quick_doc_open_definition,
                            )
                            .test_id("quick-doc.edit-source"),
                        )
                        .child(
                            secondary_button(tr("source.show_api"), store::quick_doc_show_in_api)
                                .test_id("quick-doc.show-api"),
                        ),
                )
                .into_element()
        },
    ))
}

// ---- Documentation tool window ------------------------------------------

fn doc_tool_toolbar() -> View {
    let back_enabled = store::doc_tool().with(|s| !s.view.back.is_empty());
    let forward_enabled = store::doc_tool().with(|s| !s.view.forward.is_empty());
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_1()
        .px_2()
        .py_1()
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            doc_toolbar_button(
                Lucide::ArrowLeft,
                "documentation.back",
                || false,
                store::doc_tool_back,
            )
            .test_id("documentation.back")
            .disabled(move || !back_enabled),
        )
        .child(
            doc_toolbar_button(
                Lucide::ArrowRight,
                "documentation.forward",
                || false,
                store::doc_tool_forward,
            )
            .test_id("documentation.forward")
            .disabled(move || !forward_enabled),
        )
        .child(
            doc_toolbar_button(
                Lucide::Minus,
                "documentation.decrease_font",
                || false,
                || store::doc_tool_font(-1),
            )
            .test_id("documentation.font-decrease"),
        )
        .child(
            doc_toolbar_button(
                Lucide::RotateCcw,
                "documentation.reset_font",
                || false,
                store::doc_tool_font_reset,
            )
            .test_id("documentation.font-reset"),
        )
        .child(
            doc_toolbar_button(
                Lucide::Plus,
                "documentation.increase_font",
                || false,
                || store::doc_tool_font(1),
            )
            .test_id("documentation.font-increase"),
        )
        .child(view().flex_1())
        .child(
            doc_toolbar_button(
                Lucide::ArrowUpRight,
                "documentation.open_definition",
                || false,
                store::doc_tool_open_definition,
            )
            .test_id("documentation.open-definition"),
        )
        .child(
            doc_toolbar_button(
                Lucide::BookOpen,
                "source.show_api",
                || false,
                store::doc_tool_show_in_api,
            )
            .test_id("documentation.show-api"),
        )
        .child(
            doc_toolbar_button(
                Lucide::Copy,
                "context.copy",
                || false,
                || {
                    let value = store::doc_tool().with_untracked(|s| {
                        s.view
                            .current
                            .as_ref()
                            .map(|page| page.info.contents.clone())
                            .unwrap_or_default()
                    });
                    if !value.is_empty() {
                        drop(set_clipboard_text(value));
                    }
                },
            )
            .test_id("documentation.copy"),
        )
}

pub(crate) fn tool_panel() -> impl IntoElement {
    view()
        .test_id("documentation.tool")
        .w_full()
        .h_full()
        .min_h(px(0.))
        .flex_col()
        .child(dynamic(|| doc_tool_toolbar().into_element()))
        .child(dynamic(|| {
            let Some(page) = store::doc_tool().with(|s| s.view.current.clone()) else {
                return view()
                    .w_full()
                    .p_4()
                    .child(
                        text(tr("documentation.empty_tool"))
                            .text_size(px(12.5))
                            .line_height(LineHeight::Normal)
                            .text_color(|| theme().muted_foreground),
                    )
                    .into_element();
            };
            let font = store::doc_tool().with(|s| s.view.font);
            scroll()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(view().w_full().p_3().child(doc_body(
                    "documentation-tool",
                    &page.info,
                    font,
                    store::doc_tool_link,
                )))
                .into_element()
        }))
}

// ---- Quick Definition ----------------------------------------------------

pub(crate) fn quick_definition_popup() -> impl IntoElement {
    crate::modals::dismiss_on_escape(dismiss_quick_def);
    popup_key("alt+space", dismiss_quick_def);
    if apple_keys() {
        popup_key("mod+y", dismiss_quick_def);
    }
    popup_key("up", || store::quick_def_step(false));
    popup_key("down", || store::quick_def_step(true));
    popup_key("left", || store::quick_def_step(false));
    popup_key("right", || store::quick_def_step(true));
    let focus = element_ref();
    if let Some((_, api)) = EditorTarget::active().api() {
        api.blur();
    }
    nsh_core::element::after_render(move || focus.focus());
    caret_overlay(Placement::Bottom, dismiss_quick_def, dismiss_quick_def).child(dynamic(
        move || {
            let state = store::quick_def().with(|s| s.clone());
            let Some(item) = state.items.get(state.selected).cloned() else {
                return view().into_element();
            };
            let file_name = item
                .file
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("file")
                .to_owned();
            let multiple = state.items.len() > 1;
            let mut header = view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(|| theme().border)
                .child(crate::controls::lucide_icon(Lucide::FileCode, 15., || {
                    color(theme().ring)
                }))
                .child(
                    text(SharedString::from(format!("{file_name}:{}", item.line)))
                        .test_id("quick-definition.file")
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(SharedString::from(item.label.clone()))
                        .test_id("quick-definition.label")
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                );
            if multiple {
                header = header
                    .child(
                        icon_button(
                            Lucide::ChevronLeft,
                            tr("documentation.previous_implementation"),
                            || false,
                            || store::quick_def_step(false),
                        )
                        .test_id("quick-definition.previous"),
                    )
                    .child(
                        text(SharedString::from(format!(
                            "{} / {}",
                            state.selected + 1,
                            state.items.len()
                        )))
                        .test_id("quick-definition.selector")
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        icon_button(
                            Lucide::ChevronRight,
                            tr("documentation.next_implementation"),
                            || false,
                            || store::quick_def_step(true),
                        )
                        .test_id("quick-definition.next"),
                    );
            }
            header = header
                .child(view().flex_1())
                .child(
                    icon_button(
                        Lucide::ExternalLink,
                        tr("documentation.open_editor"),
                        || false,
                        store::quick_def_open_selected,
                    )
                    .test_id("quick-definition.open-editor"),
                )
                .child(
                    icon_button(
                        Lucide::Pencil,
                        tr("documentation.edit_source"),
                        || false,
                        store::quick_def_open_selected,
                    )
                    .test_id("quick-definition.edit-source"),
                )
                .child(
                    icon_button(Lucide::X, tr("modals.close"), || false, dismiss_quick_def)
                        .test_id("quick-definition.close"),
                );
            let source = if item.source.trim().is_empty() {
                item.label.clone()
            } else {
                item.source.clone()
            };
            view()
                .test_id("quick-definition")
                .element_ref(&focus)
                .focusable(true)
                .w(px(640.))
                .max_w(relative(1.))
                .flex_col()
                .rounded(move || theme().radius)
                .bg(|| theme().popover)
                .border_1()
                .border_color(|| theme().border)
                .shadow_lg()
                .child(header)
                .child(scroll().w_full().max_h(px(360.)).min_h(px(0.)).child(
                    view().w_full().p_2().child(code::code_block(
                        "quick-definition.source",
                        source,
                        friendly_language(&item.language),
                        20,
                    )),
                ))
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .border_t_1()
                        .border_color(|| theme().border)
                        .child(
                            text(SharedString::from(item.file.display().to_string()))
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                        )
                        .child(
                            secondary_button(
                                tr("documentation.open_editor"),
                                store::quick_def_open_selected,
                            )
                            .test_id("quick-definition.open-editor-button"),
                        )
                        .child(
                            secondary_button(
                                tr("documentation.edit_source"),
                                store::quick_def_open_selected,
                            )
                            .test_id("quick-definition.edit-source-button"),
                        ),
                )
                .into_element()
        },
    ))
}

// ---- Type Info -----------------------------------------------------------

pub(crate) fn type_info_popup() -> impl IntoElement {
    crate::modals::dismiss_on_escape(dismiss_type_info);
    popup_key("ctrl+shift+p", dismiss_type_info);
    let focus = element_ref();
    if let Some((_, api)) = EditorTarget::active().api() {
        api.blur();
    }
    nsh_core::element::after_render(move || focus.focus());
    caret_overlay(Placement::Bottom, dismiss_type_info, dismiss_type_info).child(dynamic(
        move || {
            let Some(info) = store::type_info().with(|s| s.info.clone()) else {
                return view().into_element();
            };
            let mut body = view().w_full().flex_col().gap_1();
            body = body
                .child(
                    text(tr("documentation.expression"))
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(SharedString::from(info.expression.clone()))
                        .test_id("type-info.expression")
                        .font_family("monospace")
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(tr("documentation.type"))
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(SharedString::from(info.type_name.clone()))
                        .test_id("type-info.type")
                        .font_family("monospace")
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(crate::theme::link),
                );
            if let Some(signature) = &info.signature {
                body = body.child(
                    text(SharedString::from(signature.clone()))
                        .test_id("type-info.signature")
                        .font_family("monospace")
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                );
            }
            view()
                .test_id("type-info")
                .element_ref(&focus)
                .focusable(true)
                .w(px(360.))
                .max_w(relative(1.))
                .flex_col()
                .rounded(move || theme().radius)
                .bg(|| theme().popover)
                .border_1()
                .border_color(|| theme().border)
                .shadow_lg()
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .px_2()
                        .py_1()
                        .border_b_1()
                        .border_color(|| theme().border)
                        .child(
                            text(tr("documentation.type_info"))
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(|| theme().foreground),
                        )
                        .child(view().flex_1())
                        .child(
                            icon_button(Lucide::X, tr("modals.close"), || false, dismiss_type_info)
                                .test_id("type-info.close"),
                        ),
                )
                .child(view().w_full().p_2p5().child(body))
                .into_element()
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{app_services, set_app_services};
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreResult, Diagnostic, DocLink, DocMetadata, DocumentationInfo, LanguageId,
        LocationLink, LspService, ParameterInfo, QuickDefinition, SignatureHelp, SignatureInfo,
        TextPosition, TextRange, TypeInfo,
    };
    use std::{path::Path, time::Duration};

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    fn sample_doc() -> DocumentationInfo {
        DocumentationInfo {
            contents: "function pushUrl(options: RouterOptions): Promise<void>".into(),
            title: "pushUrl".into(),
            signature: "function pushUrl(options: RouterOptions): Promise<void>".into(),
            summary: "Navigates to [RouterOptions](symbol:RouterOptions).".into(),
            metadata: DocMetadata {
                since: "12".into(),
                syscap: "SystemCapability.Test.Router".into(),
                permission: "ohos.permission.TEST".into(),
                atomicservice: true,
                form: true,
                crossplatform: true,
                deprecated: "since 18 use go instead".into(),
            },
            parameters: vec![ParameterInfo {
                label: "options".into(),
                documentation: Some("Describes the router options.".into()),
            }],
            example: "router.pushUrl({ url: 'pages/Index' })".into(),
            range: Some(TextRange::default()),
            location: Some(LocationLink {
                file: "active.ets".into(),
                range: TextRange::default(),
            }),
            links: vec![DocLink {
                label: "RouterOptions".into(),
                target: "RouterOptions".into(),
            }],
        }
    }

    struct InfoLsp;
    impl LspService for InfoLsp {
        fn name(&self) -> &'static str {
            "quick-info-test"
        }
        fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, _: &Path, text: &str) -> CoreResult<String> {
            Ok(text.into())
        }
        fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(Vec::new())
        }
        fn documentation(
            &self,
            _: &Path,
            _: &str,
            _: TextPosition,
        ) -> CoreResult<Option<DocumentationInfo>> {
            Ok(Some(sample_doc()))
        }
        fn documentation_for_symbol(
            &self,
            _: Option<&Path>,
            symbol: &str,
        ) -> CoreResult<Option<DocumentationInfo>> {
            if symbol == "RouterOptions" {
                return Ok(Some(DocumentationInfo {
                    contents: "interface RouterOptions { url: string }".into(),
                    title: "RouterOptions".into(),
                    signature: "interface RouterOptions { url: string }".into(),
                    summary: "Resolved symbol documentation.".into(),
                    ..Default::default()
                }));
            }
            Ok(None)
        }
        fn quick_definition(
            &self,
            _: &Path,
            _: &str,
            _: TextPosition,
        ) -> CoreResult<Vec<QuickDefinition>> {
            Ok(vec![
                QuickDefinition {
                    file: "active.ets".into(),
                    range: TextRange::default(),
                    label: "Helper".into(),
                    language: "arkts".into(),
                    source: "export struct Helper {\n  build() {}\n}".into(),
                    line: 1,
                    kind: None,
                },
                QuickDefinition {
                    file: "inactive.rs".into(),
                    range: TextRange::default(),
                    label: "Chime".into(),
                    language: "arkts".into(),
                    source: "export class Chime implements Helper {}".into(),
                    line: 3,
                    kind: None,
                },
            ])
        }
        fn type_info(&self, _: &Path, _: &str, _: TextPosition) -> CoreResult<Option<TypeInfo>> {
            Ok(Some(TypeInfo {
                expression: "total".into(),
                type_name: "number".into(),
                signature: Some("const total: number".into()),
                documentation: None,
                range: None,
            }))
        }
        fn signature_help(
            &self,
            _: &Path,
            _: &str,
            _: TextPosition,
        ) -> CoreResult<Option<SignatureHelp>> {
            Ok(Some(SignatureHelp {
                signatures: vec![SignatureInfo {
                    label: "add(a: number, b: number): number".into(),
                    documentation: Some("Adds numbers".into()),
                    parameters: vec![
                        ParameterInfo {
                            label: "a: number".into(),
                            documentation: None,
                        },
                        ParameterInfo {
                            label: "b: number".into(),
                            documentation: None,
                        },
                    ],
                }],
                active_signature: 0,
                active_parameter: 1,
            }))
        }
    }

    #[component]
    fn QuickInfoHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        crate::plugins::bind_shortcuts();
        store::close_editor_quick_popups();
        store::hide_signature();
        store::clear_hover_tooltip();
        store::doc_tool().set(Default::default());
        store::seed_plugin_editor_arkts(
            "import router from '@ohos.router';\nrouter.pushUrl(options);\nadd(1, 2);",
        );
        store::set_editor_cursor(1, 8);
        view()
            .size_full()
            .relative()
            .flex_col()
            .on_key_down(|event: &nsh_core::KeyEvent| {
                if event.key.as_ref() == "Escape"
                    && !event.is_composing
                    && !crate::modals::is_open()
                {
                    store::clear_hover_tooltip();
                    store::hide_signature();
                }
            })
            .child(text(|| {
                let (line, column) = store::cursor_position();
                format!("Cursor {line}:{column}")
            }))
            .child(text(|| format!("Guard {}", crate::modals::is_open())))
            .child(text(|| format!("QuickOpen {}", store::quick_doc_open())))
            .child(text(|| {
                format!("Pinned {}", store::quick_doc().with(|s| s.pinned))
            }))
            .child(text(|| {
                format!("Font {}", store::quick_doc().with(|s| s.view.font))
            }))
            .child(text(|| {
                format!("HoverPinned {}", store::hover_doc_pinned())
            }))
            .child(text(|| {
                format!(
                    "Title {}",
                    store::quick_doc().with(|s| {
                        s.view
                            .current
                            .as_ref()
                            .map(|page| page.info.title.clone())
                            .unwrap_or_default()
                    })
                )
            }))
            .child(text(|| {
                format!("Help {}", store::signature_help().is_some())
            }))
            .child(text(|| {
                format!(
                    "Tool {}",
                    store::doc_tool().with(|s| {
                        s.view
                            .current
                            .as_ref()
                            .map(|page| page.info.title.clone())
                            .unwrap_or_default()
                    })
                )
            }))
            .child(text(|| format!("Active {:?}", store::active_file_index())))
            .child(text(|| {
                format!("Everywhere {}", crate::plugins::everywhere_open())
            }))
            .child(secondary_button("Prepare call", || {
                store::seed_plugin_editor_arkts("add(1, 2);");
                store::set_editor_cursor(0, 7);
            }))
            .child(secondary_button("Show hover", || {
                store::request_pane_hover(false, 1, 8, &[], 80., 260.);
            }))
            .child(secondary_button("Clear hover", store::clear_hover_tooltip))
            .child(secondary_button("Hide signature", store::hide_signature))
            .child(when(store::quick_doc_open, quick_doc_popup))
            .child(when(store::quick_def_open, quick_definition_popup))
            .child(when(store::type_info_open, type_info_popup))
            .child(when(
                || store::doc_tool().with(|s| s.view.current.is_some()),
                tool_panel,
            ))
            .child(when(
                || store::hover_tooltip().is_some(),
                crate::workspace::hover_tooltip_popup,
            ))
    }

    fn start() -> (Restore, Headless) {
        let original = app_services();
        let restore = Restore(original.clone());
        set_app_services(AppServices {
            lsp: std::sync::Arc::new(InfoLsp),
            ..original
        });
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<QuickInfoHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1100.), px(760.));
        let app = Headless::start(config).expect("quick info harness");
        (restore, app)
    }

    #[test]
    fn quick_documentation_shows_arktsdoc_badges_links_history_and_pinning() -> Result<(), String> {
        let (_restore, mut app) = start();
        app.wait_for("Cursor 1:8")?;
        app.wait_for("Guard false")?;
        app.press_key("f1")?;
        app.wait_for("id:quick-doc")?;
        app.wait_for("Guard true")?;
        app.wait_for("@since 12")?;
        app.wait_for("@syscap SystemCapability.Test.Router")?;
        app.wait_for("@permission ohos.permission.TEST")?;
        app.wait_for("@atomicservice")?;
        app.wait_for("@form")?;
        app.wait_for("@crossplatform")?;
        app.wait_for("@deprecated since 18 use go instead")?;
        app.wait_for("Describes the router options.")?;
        app.press("id:quick-doc.link.0")?;
        app.wait_for("Title RouterOptions")?;
        app.press("id:quick-doc.back")?;
        app.wait_for("Title pushUrl")?;
        app.press("id:quick-doc.forward")?;
        app.wait_for("Title RouterOptions")?;
        app.press("id:quick-doc.font-increase")?;
        app.wait_for("Font 1")?;
        app.press("id:quick-doc.font-decrease")?;
        app.wait_for("Font 0")?;
        app.press("id:quick-doc.pin")?;
        app.wait_for("Pinned true")?;
        app.press("id:quick-doc.pin")?;
        app.wait_for("Pinned false")?;
        app.press("id:quick-doc.open-tool-window")?;
        app.wait_for_gone("id:quick-doc", Duration::from_secs(1))?;
        app.wait_for("Tool RouterOptions")?;
        app.wait_for("id:documentation.tool")?;
        app.press_key("f1")?;
        app.wait_for("id:quick-doc")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:quick-doc", Duration::from_secs(1))?;
        app.wait_for("Guard false")?;
        Ok(())
    }

    #[test]
    fn quick_definition_switches_implementations_and_opens_source() -> Result<(), String> {
        let (_restore, mut app) = start();
        app.wait_for("Cursor 1:8")?;
        app.press_key("alt+space")?;
        app.wait_for("id:quick-definition")?;
        app.wait_for("export struct Helper {")?;
        app.wait_for("1 / 2")?;
        app.press("id:quick-definition.next")?;
        app.wait_for("export class Chime implements Helper {}")?;
        app.wait_for("2 / 2")?;
        app.press("id:quick-definition.previous")?;
        app.wait_for("export struct Helper {")?;
        app.press("id:quick-definition.next")?;
        app.wait_for("export class Chime implements Helper {}")?;
        app.press("id:quick-definition.open-editor")?;
        app.wait_for_gone("id:quick-definition", Duration::from_secs(1))?;
        app.wait_for("Active Some(1)")?;
        app.press_key("alt+space")?;
        app.wait_for("id:quick-definition")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:quick-definition", Duration::from_secs(1))?;
        app.wait_for("Guard false")?;
        Ok(())
    }

    #[test]
    fn type_info_and_manual_parameter_info_work_from_the_keyboard() -> Result<(), String> {
        let (_restore, mut app) = start();
        app.wait_for("Cursor 1:8")?;
        app.press_key("ctrl+shift+p")?;
        app.wait_for("id:type-info")?;
        app.wait_for("number")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:type-info", Duration::from_secs(1))?;
        app.wait_for("Guard false")?;
        app.press("Prepare call")?;
        app.wait_for("Cursor 0:7")?;
        app.press_key("mod+p")?;
        app.wait_for("Help true")?;
        app.wait_for("Everywhere false")?;
        app.press("Hide signature")?;
        app.wait_for("Help false")?;
        Ok(())
    }

    #[test]
    fn hover_documentation_pins_and_closes_on_escape() -> Result<(), String> {
        let (_restore, mut app) = start();
        app.wait_for("Cursor 1:8")?;
        app.press("Show hover")?;
        app.wait_for("id:editor-hover")?;
        app.wait_for("@since 12")?;
        app.wait_for("id:editor-hover.link.0")?;
        app.press("id:documentation.pin")?;
        app.wait_for("HoverPinned true")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:editor-hover", Duration::from_secs(1))?;
        app.wait_for("HoverPinned false")?;
        Ok(())
    }
}
