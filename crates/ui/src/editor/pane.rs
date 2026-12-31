//! 多标签主/分屏代码编辑器及 LSP 诊断、补全、Hover 与断点装饰适配。

mod completion;
mod expression;

use std::{cell::RefCell, rc::Rc, time::Duration};

use nsh_base::editor::{
    EditorApi, EditorCodeActionRequest, EditorCompletionItem, EditorCompletionKind,
    EditorCompletionRequest, EditorContextMenuEvent, EditorDecoration, EditorDefinitionRequest,
    EditorDefinitionTrigger, EditorDiagnostic, EditorDiagnosticSeverity, EditorFoldRange,
    EditorGutterMark, EditorGutterPlacement, EditorHoverEvent, EditorOverviewRulerLane,
    EditorOverviewRulerMark, EditorPosition, EditorRange, EditorSelection, EditorTextPressEvent,
};
use nsh_base::{editor, resizable_panel, resizable_panel_group, theme};
use nsh_core::LineHeight;
use nsh_core::geometry::Axis;
use nsh_core::prelude::*;
use open_deveco_core::{
    BreakpointRuntimeStatus, CompletionKind, DiagnosticSeverity, MediaKind, SourceBreakpoint,
    TextPosition, TextRange,
};

use super::{PaneEditorTypography, code_label_style};
use crate::controls::lucide_icon;
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::plugins::{self, EditorTarget};
use crate::store::{self, GroupId, SplitAxis, breadcrumbs::Position};
use open_deveco_core::model::TabPosition;

pub fn editor_pane() -> impl IntoElement {
    use plugins::vcs::diff_tabs;
    // Switching buffers can reuse the editor without firing its hover-end event.
    let active = computed(store::active_file_index);
    store::watch_companion();
    let group_count = computed(|| store::group_ids().len());
    let was_split = std::cell::Cell::new(false);
    effect(move || {
        let split = group_count.get() > 1;
        if was_split.replace(split) && !split {
            untracked(|| {
                super::find::clear_split();
                diff_tabs::close_group(true);
                crate::windows::resources::string_tabs::close_group(true);
                super::compare::close_group(true);
                store::focus_group(GroupId::PRIMARY);
                crate::projects::after_render(|| EditorTarget::Primary.focus_source());
            });
        }
    });
    let occupied = computed(|| {
        store::active_file_index().is_some()
            || diff_tabs::has_tabs(false)
            || crate::windows::resources::string_tabs::has_tabs(false)
            || super::compare::has_tabs(false)
            || super::compare::has_tabs(true)
            || store::group_ids().into_iter().any(|group| {
                !group.is_primary()
                    && (store::pane_file_index(group).is_some()
                        || diff_tabs::has_tabs(true)
                        || crate::windows::resources::string_tabs::has_tabs(true))
            })
    });
    effect(move || {
        let _ = active.get();
        store::clear_hover_tooltip();
        store::close_editor_quick_popups();
    });
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .can_drop(super::group_tabs::accepts_tab)
        .on_drop(|event: &DragEvent| super::group_tabs::detach_drop(event))
        .child(when(
            move || occupied.get(),
            || {
                let layout = computed(store::layout_shape);
                view()
                    .flex_1()
                    .w_full()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .child(dynamic(move || layout_node(layout.get(), Vec::new())))
            },
        ))
        .child(when(
            move || !occupied.get() && store::loading::editor_loading(),
            || {
                view().relative().flex_1().w_full().min_h(px(0.)).child(
                    crate::modals::loading::inline_placeholder(
                        "editor-area-loading",
                        tr("loading.restoring_session"),
                    ),
                )
            },
        ))
        .child(when(
            move || !occupied.get() && !store::loading::editor_loading(),
            empty_editor,
        ))
        .child(when(super::conflict::is_open, super::conflict::dialog))
        .child(when(
            super::encoding_conflict::is_open,
            super::encoding_conflict::dialog,
        ))
}

fn empty_editor() -> impl IntoElement {
    let roomy = signal(false);
    view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .on_layout(move |bounds: &Bounds<Points>| {
            roomy.set(bounds.size.width >= px(300.) && bounds.size.height >= px(180.));
        })
        .items_center()
        .justify_center()
        .overflow_hidden()
        .child(
            when(
                move || roomy.get(),
                || {
                    let mut actions = view().flex_col().max_w(relative(0.92)).gap_1();
                    for id in [
                        "workbench.everywhere",
                        "menu.find_in_files",
                        "navigation.recent_locations",
                        "workbench.commands",
                    ] {
                        let action = crate::workbench::action(id);
                        actions = actions.child(
                            crate::controls::button()
                                .test_id(&format!("empty-editor.{id}"))
                                .accessibility_label(tr(id))
                                .on_press(action.run)
                                .disabled(move || !(action.enabled)())
                                .cursor_pointer()
                                .flex_row()
                                .items_center()
                                .justify_start()
                                .gap_2()
                                .px_2()
                                .min_h(px(28.))
                                .rounded(px(4.))
                                .hover(|s| s.bg(|| theme().accent))
                                .child(
                                    text(tr(id))
                                        .min_w(px(0.))
                                        .truncate()
                                        .text_size(px(14.))
                                        .text_color(|| theme().muted_foreground),
                                )
                                .child(
                                    text(move || crate::controls::command_shortcut_label(id))
                                        .flex_shrink_0()
                                        .text_size(px(14.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(|| theme().foreground),
                                ),
                        );
                    }
                    actions
                },
            )
            .otherwise(|| {
                text(tr("editor.no_open_file"))
                    .test_id("empty-editor.placeholder")
                    .truncate()
                    .text_size(px(14.))
                    .text_color(|| theme().muted_foreground)
            }),
        )
        .child(
            text(tr("editor.no_open_file_hint"))
                .max_w(relative(0.92))
                .truncate()
                .mt_2()
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().muted_foreground),
        )
}

/// Render the recursive split tree. Weights are read reactively by each
/// splitter so dragging a handle never rebuilds editor instances.
fn layout_node(node: store::LayoutNode, path: Vec<usize>) -> AnyElement {
    match node {
        store::LayoutNode::Leaf(group) => view()
            .key(format!("editor-group-{}", group.index()))
            .size_full()
            .child(group_editor(group))
            .into_element(),
        store::LayoutNode::Branch { axis, children } => {
            let horizontal = axis == SplitAxis::Horizontal;
            let extent = signal(0f32);
            let count = children.len().max(1);
            let resize_path = path.clone();
            let mut group = resizable_panel_group()
                .axis(move || {
                    if horizontal {
                        Axis::Horizontal
                    } else {
                        Axis::Vertical
                    }
                })
                .on_resize(move |sizes: &Vec<Points>| {
                    let values: Vec<f32> = sizes.iter().map(|size| size.0).collect();
                    store::set_split_weights(&resize_path, &values);
                })
                .handle_class("bg-border group-hover:bg-primary group-active:bg-primary");
            for (index, child) in children.into_iter().enumerate() {
                let mut child_path = path.clone();
                child_path.push(index);
                let weights_path = path.clone();
                let fallback = 1.0 / count as f32;
                group = group.child(
                    resizable_panel()
                        .size(move || {
                            let total = extent.get();
                            let ratio = store::split_weight(&weights_path, index, fallback);
                            (total > 1.0).then(|| {
                                px((total - count.saturating_sub(1) as f32).max(1.0) * ratio)
                            })
                        })
                        .min_size(px(store::EDITOR_PANE_MIN))
                        .child(layout_node(child, child_path)),
                );
            }
            let extent_path = path.clone();
            view()
                .size_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .on_layout(move |bounds: &Bounds<Points>| {
                    let value = if horizontal {
                        bounds.size.width.0
                    } else {
                        bounds.size.height.0
                    };
                    extent.set(value);
                    store::set_split_extent(&extent_path, value);
                })
                .child(group)
                .into_element()
        }
    }
}

#[cfg(test)]
pub(super) fn split_editor_view() -> impl IntoElement {
    group_editor(GroupId::SPLIT)
}

fn editor_body(group: GroupId) -> AnyElement {
    use plugins::vcs::diff_tabs;
    let legacy = !group.is_primary();
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        // The editor instance owns selection, viewport and undo history.
        // A comparison covers the group temporarily without recreating it.
        .child(source_editor(group).style_when(
            move || super::covered(group) || super::annotate::active(group),
            |s| s.hidden(),
        ))
        .child(when(
            move || super::annotate::active(group) && !super::covered(group),
            move || {
                view()
                    .flex_1()
                    .w_full()
                    .min_w(px(0.))
                    .min_h(px(0.))
                    .child(dynamic(move || super::annotate::revision_view(group)))
            },
        ))
        .child(crate::windows::resources::string_tabs::pane(legacy))
        .child(when(
            move || diff_tabs::visible(legacy),
            move || diff_tabs::content(legacy),
        ))
        .child(when(
            move || super::compare::visible(legacy),
            move || super::compare::content(legacy),
        ))
        .into_element()
}

fn group_editor(group: GroupId) -> impl IntoElement {
    let position = computed(|| store::editor_pref(|p| p.editor_options.editor_tabs.position));
    dynamic(move || match position.get() {
        TabPosition::Top => view()
            .size_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .flex_col()
            .child(super::group_tabs::tab_bar(group))
            .child(editor_body(group))
            .into_element(),
        TabPosition::Bottom => view()
            .size_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .flex_col()
            .child(editor_body(group))
            .child(super::group_tabs::tab_bar(group))
            .into_element(),
        TabPosition::Left => view()
            .size_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .flex_row()
            .child(super::group_tabs::tab_bar_side(group, false))
            .child(editor_body(group))
            .into_element(),
        TabPosition::Right => view()
            .size_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .flex_row()
            .child(editor_body(group))
            .child(super::group_tabs::tab_bar_side(group, true))
            .into_element(),
        TabPosition::None => view()
            .size_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .child(editor_body(group))
            .into_element(),
    })
}

fn source_editor(group: GroupId) -> View {
    let markdown =
        move || store::pane_path(group).is_some_and(|p| super::markdown::is_markdown_path(&p));
    let svg = move || {
        store::pane_path(group).is_some_and(|p| MediaKind::from_path(&p) == Some(MediaKind::Svg))
    };
    let mode = signal(super::markdown::PreviewMode::Split);
    let scroll = super::markdown::ScrollSync::new(group, mode);
    let breadcrumbs = super::breadcrumbs::Bar::new(group);
    view()
        .can_drop(|value: &DragValue| value.downcast_ref::<store::kit::DraggedSnippet>().is_some())
        .on_drop(|event: &DragEvent| {
            if let Some(drag) = event
                .value
                .downcast_ref::<store::kit::DraggedSnippet>()
                .cloned()
            {
                store::kit::prepare_and_insert(drag.snippet, drag.reason);
            }
        })
        .flex_col()
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .child(breadcrumbs.slot(Position::Top))
        .child(super::banner::slot(group))
        .child(
            when(
                move || {
                    store::pane_path(group).is_some_and(|path| store::analysis::is_package(&path))
                },
                move || {
                    // Keep the analysis and its selection across unrelated store updates.
                    let package = computed(move || store::pane_path(group));
                    dynamic(move || match package.get() {
                        Some(path) => super::package::inspector(path, group).into_element(),
                        None => view().into_element(),
                    })
                },
            )
            .otherwise(move || {
                when(
                    move || {
                        store::pane_path(group).is_some_and(|path| {
                            MediaKind::from_path(&path) == Some(MediaKind::Raster)
                        })
                    },
                    move || {
                        dynamic(move || {
                            let Some(path) = store::pane_path(group) else {
                                return view().into_element();
                            };
                            if group.is_primary() {
                                super::media::media_preview_view(&path).into_element()
                            } else {
                                super::media::preview::<true>(&path).into_element()
                            }
                        })
                    },
                )
                .otherwise(move || {
                    view()
                        .flex_1()
                        .w_full()
                        .min_h(px(0.))
                        .flex_col()
                        .child(when(markdown, move || {
                            super::markdown::preview_toolbar(mode)
                        }))
                        .child(when(svg, move || super::media::svg_toolbar(mode)))
                        .child(
                            view()
                                .flex_1()
                                .w_full()
                                .min_h(px(0.))
                                .flex_row()
                                .child(when(
                                    move || {
                                        (!markdown() && !svg())
                                            || mode.get() != super::markdown::PreviewMode::Preview
                                    },
                                    move || {
                                        let source = each(
                                            move || store::pane_document(group),
                                            Clone::clone,
                                            move |_, _| {
                                                let sync = untracked(markdown).then_some(scroll);
                                                code_editor_pane(group, breadcrumbs.cursor, sync)
                                            },
                                        );
                                        let content = if group.is_primary() {
                                            plugins::editor_workspace(super::manifest::workspace(
                                                source,
                                            ))
                                            .into_element()
                                        } else {
                                            source.into_element()
                                        };
                                        view()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .h_full()
                                            .flex_col()
                                            .child(content)
                                    },
                                ))
                                .child(when(
                                    move || {
                                        (markdown() || svg())
                                            && mode.get() != super::markdown::PreviewMode::Editor
                                    },
                                    move || {
                                        let path = computed(move || store::pane_path(group));
                                        view()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .h_full()
                                            .border_l_1()
                                            .border_color(|| theme().border)
                                            .child(dynamic(move || {
                                                let Some(path) = path.get() else {
                                                    return view().into_element();
                                                };
                                                if MediaKind::from_path(&path)
                                                    == Some(MediaKind::Svg)
                                                {
                                                    return if group.is_primary() {
                                                        super::media::svg_live_preview::<false>()
                                                            .into_element()
                                                    } else {
                                                        super::media::svg_live_preview::<true>()
                                                            .into_element()
                                                    };
                                                }
                                                super::markdown::markdown_preview_view(
                                                    path, group, scroll,
                                                )
                                                .into_element()
                                            }))
                                    },
                                )),
                        )
                })
            }),
        )
        .child(breadcrumbs.slot(Position::Bottom))
}
fn to_editor_diagnostics(diags: Vec<open_deveco_core::Diagnostic>) -> Vec<EditorDiagnostic> {
    super::inspection::visual_diagnostics(&diags)
        .into_iter()
        .map(|d| {
            let line0 = d.line.saturating_sub(1);
            let col0 = d.column.saturating_sub(1);
            let mut ed = EditorDiagnostic::default();
            ed.range = match d.range {
                Some(range) => EditorRange::new(
                    EditorPosition::new(range.start.line, range.start.column),
                    EditorPosition::new(range.end.line, range.end.column),
                ),
                None => EditorRange::new(
                    EditorPosition::new(line0, col0),
                    EditorPosition::new(line0, col0.saturating_add(4)),
                ),
            };
            ed.severity = match d.severity {
                DiagnosticSeverity::Error => EditorDiagnosticSeverity::Error,
                DiagnosticSeverity::Warning => EditorDiagnosticSeverity::Warning,
                DiagnosticSeverity::Information => EditorDiagnosticSeverity::Info,
                DiagnosticSeverity::Hint => EditorDiagnosticSeverity::Hint,
            };
            ed.message = crate::i18n::diagnostic_message(&d).into();
            ed.code = d.code.map(Into::into);
            ed.source = Some("Open-DevEco LSP".into());
            ed
        })
        .collect()
}

fn to_editor_completion_kind(kind: CompletionKind) -> EditorCompletionKind {
    match kind {
        CompletionKind::Keyword => EditorCompletionKind::Keyword,
        CompletionKind::Function => EditorCompletionKind::Function,
        CompletionKind::Method => EditorCompletionKind::Method,
        CompletionKind::Class => EditorCompletionKind::Class,
        CompletionKind::Struct => EditorCompletionKind::Struct,
        CompletionKind::Interface => EditorCompletionKind::Interface,
        CompletionKind::Property => EditorCompletionKind::Property,
        CompletionKind::Variable => EditorCompletionKind::Variable,
        CompletionKind::Snippet => EditorCompletionKind::Snippet,
        CompletionKind::Text => EditorCompletionKind::Text,
    }
}

fn utf16_byte_offset(line: &str, start_utf16: u32) -> Option<usize> {
    let mut units = 0u32;
    for (at, ch) in line.char_indices() {
        if units == start_utf16 {
            return Some(at);
        }
        units += ch.len_utf16() as u32;
        if units > start_utf16 {
            return None;
        }
    }
    None
}

// Reuse the indexed matches instead of running pattern searches in a render pass.
// Only apply a decoration when the indexed text still matches the editor buffer.
fn todo_decorations(
    path: &std::path::Path,
    content: &str,
    bold_weight: FontWeight,
) -> Vec<EditorDecoration> {
    store::todo::index().with(|index| {
        let Some(rules) = &index.rules else {
            return Vec::new();
        };
        let mut lines: std::collections::BTreeMap<
            u32,
            Vec<(
                &open_deveco_core::TodoMatch,
                &open_deveco_core::model::TodoRule,
            )>,
        > = std::collections::BTreeMap::new();
        for item in index.items.iter().filter(|m| m.path == path) {
            if let Some(rule) = rules.rules.iter().find(|r| r.pattern == item.name) {
                lines.entry(item.line).or_default().push((item, rule));
            }
        }
        if lines.is_empty() {
            return Vec::new();
        }
        let mut decorations = Vec::new();
        for (i, line) in content.lines().enumerate() {
            let Some(entries) = lines.remove(&(i as u32 + 1)) else {
                continue;
            };
            for (item, rule) in entries {
                let Some(text) = item.text.lines().next() else {
                    continue;
                };
                let start = item.column.saturating_sub(1);
                let Some(byte) = utf16_byte_offset(line, start) else {
                    continue;
                };
                if !line[byte..].starts_with(text) {
                    continue;
                }
                let span = EditorRange::new(
                    EditorPosition::new(i as u32, start),
                    EditorPosition::new(i as u32, start + text.encode_utf16().count() as u32),
                );
                let style = crate::highlighter::SyntaxStyle {
                    color: Hsla::parse_hex(&rule.foreground)
                        .unwrap_or_else(|_| color(theme().muted_foreground)),
                    background: Hsla::parse_hex(&rule.background).ok(),
                    stripe: Hsla::parse_hex(&rule.stripe).ok(),
                    bold: rule.bold,
                    italic: rule.italic,
                    underline: false,
                    effect: Hsla::parse_hex(&rule.effect_color)
                        .ok()
                        .map(|color| (rule.effect, color)),
                };
                let decoration = plugins::syntax_decoration_with_weight(span, style, bold_weight);
                // The editor caches row spans by content; repeat the bold
                // decoration per weight step so rows rebuild when the
                // configured bold weight changes without altering the look.
                let repeats = super::typography::weight_refresh_repeats(bold_weight);
                for _ in 0..=repeats {
                    decorations.push(decoration.clone());
                }
            }
            if lines.is_empty() {
                break;
            }
        }
        decorations
    })
}

pub(crate) fn breakpoint_decoration_class(
    bp: &SourceBreakpoint,
    status: &BreakpointRuntimeStatus,
) -> &'static str {
    match status {
        BreakpointRuntimeStatus::Disabled => "bg-gray-400",
        BreakpointRuntimeStatus::Pending => "bg-gray-400/60 border border-amber-400",
        BreakpointRuntimeStatus::Unverified { .. } => "bg-transparent border border-amber-500",
        BreakpointRuntimeStatus::Failed { .. } => "bg-red-500/20 border border-red-500",
        BreakpointRuntimeStatus::Verified { .. } | BreakpointRuntimeStatus::Idle => {
            if !bp.enabled {
                "bg-gray-400"
            } else if bp.log_message.is_some() {
                "bg-green-500"
            } else if bp.condition.is_some() || bp.hit_condition.is_some() {
                "bg-orange-500"
            } else {
                "bg-red-500"
            }
        }
    }
}

fn to_editor_decorations_with_status(
    breakpoints: Vec<(SourceBreakpoint, BreakpointRuntimeStatus)>,
    paused_line: Option<u32>,
) -> Vec<EditorDecoration> {
    let mut decos = Vec::new();
    for (bp, status) in breakpoints {
        let line1 = bp.line;
        let mark = breakpoint_decoration_class(&bp, &status);
        let line0 = line1.saturating_sub(1);
        let pos = EditorPosition::new(line0, 0);
        let mut gutter = EditorGutterMark::default();
        gutter.placement = EditorGutterPlacement::Lines;
        gutter.class = Some(mark.into());

        let mut ruler = EditorOverviewRulerMark::default();
        ruler.lane = EditorOverviewRulerLane::Left;
        ruler.class = Some(mark.into());

        let mut dec = EditorDecoration::default();
        dec.range = EditorRange::new(pos, pos);
        dec.gutter = Some(gutter);
        dec.overview_ruler = Some(ruler);
        decos.push(dec);
    }
    if let Some(line1) = paused_line {
        let line0 = line1.saturating_sub(1);
        let pos = EditorPosition::new(line0, 0);
        let mut gutter = EditorGutterMark::default();
        gutter.placement = EditorGutterPlacement::Lines;
        gutter.class = Some("bg-amber-400".into());

        let mut dec = EditorDecoration::default();
        dec.range = EditorRange::new(pos, pos);
        dec.line_class = Some("bg-amber-500/20".into());
        dec.gutter = Some(gutter);
        decos.push(dec);
    }
    decos
}

#[cfg(test)]
fn to_editor_decorations(
    breakpoints: Vec<open_deveco_core::SourceBreakpoint>,
    paused_line: Option<u32>,
) -> Vec<EditorDecoration> {
    let with_status = breakpoints
        .into_iter()
        .map(|bp| {
            let status = store::breakpoint_runtime_status(&bp);
            (bp, status)
        })
        .collect();
    to_editor_decorations_with_status(with_status, paused_line)
}

fn hint_labels(split: GroupId) -> impl Iterator<Item = EditorDecoration> {
    store::inlay_hints(split).into_iter().map(|h| {
        let pos = EditorPosition::new(h.position.line, h.position.column);
        let mut d = EditorDecoration::default();
        d.range = EditorRange::new(pos, pos);
        d.label = Some(h.label.into());
        d.label_class = Some("bg-muted text-muted-foreground rounded-sm px-1".into());
        d.label_style = Some(code_label_style(12.));
        d
    })
}

fn inline_debug_labels(split: GroupId) -> Vec<EditorDecoration> {
    store::active_inline_debug_values(split)
        .into_iter()
        .map(|entry| {
            let pos = EditorPosition::new(entry.line0, entry.col_utf16);
            let mut d = EditorDecoration::default();
            d.range = EditorRange::new(pos, pos);
            d.label = Some(format!("  // {}", entry.label).into());
            d.label_class =
                Some("text-amber-600 dark:text-amber-400/90 italic pl-2 select-none".into());
            d.label_style = Some(code_label_style(12.));
            d
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GutterBpAction {
    TogglePresence,
    ToggleEnabled,
}

pub(crate) fn gutter_breakpoint_action(has_breakpoint: bool, shift: bool) -> GutterBpAction {
    if has_breakpoint && shift {
        GutterBpAction::ToggleEnabled
    } else {
        GutterBpAction::TogglePresence
    }
}

#[derive(Clone, Default, PartialEq)]
struct ConditionDraft {
    point: open_deveco_core::SourceBreakpoint,
    x: f32,
    y: f32,
}

// Each editor pane owns its draft. Tie the shortcut guard to the mounted
// popover so closing a split cannot leave its workspace blocked.
#[derive(Clone, Default)]
struct ConditionEditors(usize);

pub(crate) fn condition_open() -> bool {
    crate::projects::local::<ConditionEditors>().with(|open| open.0 != 0)
        || super::conflict::is_open()
        || super::encoding_conflict::is_open()
}

fn apply_condition_draft(
    point: &open_deveco_core::SourceBreakpoint,
    condition: &str,
    hits: &str,
    log: &str,
    enabled: bool,
    suspend: bool,
    temporary: bool,
) -> open_deveco_core::SourceBreakpoint {
    let mut updated = point.clone();
    let condition = condition.trim();
    let hits = hits.trim();
    let log = log.trim();
    updated.enabled = enabled;
    updated.temporary = temporary;
    updated.verified = false;
    updated.verification_message = None;
    updated.condition = (!condition.is_empty()).then(|| condition.to_owned());
    updated.hit_condition = (!hits.is_empty()).then(|| hits.to_owned());
    updated.log_message = (!log.is_empty()).then(|| log.to_owned());
    if suspend != point.suspends() {
        updated.suspend = Some(suspend);
    }
    updated
}

fn condition_popover(
    slot: Signal<Option<ConditionDraft>>,
    target: EditorTarget,
) -> impl IntoElement {
    use crate::controls::{primary_button, secondary_button, text_field};
    let open = crate::projects::local::<ConditionEditors>();
    open.update(|n| n.0 += 1);
    cleanup(move || {
        if let Some(ConditionEditors(count)) = open.try_get() {
            open.set(ConditionEditors(count - 1));
        }
    });
    let close = move || {
        slot.set(None);
        crate::projects::after_render(move || target.focus_source());
    };
    let expanded = signal(None::<expression::Expression>);
    overlay()
        .on_press_outside(move |_: &Point<Points>| {
            if expanded.get_untracked().is_none() {
                close();
            }
        })
        .anchor_point(move || {
            slot.with(|d| {
                d.as_ref()
                    .map(|c| Point::new(px(c.x), px(c.y)))
                    .unwrap_or_default()
            })
        })
        .placement(Placement::Bottom)
        .align(Align::Start)
        .offset(px(6.))
        .margin(px(8.))
        .child(dynamic(move || {
            let Some(draft) = slot.get() else {
                return view().into_element();
            };
            let cond = signal(draft.point.condition.clone().unwrap_or_default());
            let hits = signal(draft.point.hit_condition.clone().unwrap_or_default());
            let log = signal(draft.point.log_message.clone().unwrap_or_default());
            let enabled = signal(draft.point.enabled);
            let suspend = signal(draft.point.suspends());
            let temporary = signal(draft.point.temporary);
            let point = draft.point.clone();
            let editing = move || expanded.get().is_some();
            crate::modals::dismiss_on_escape(move || {
                if expanded.get_untracked().is_some() {
                    expression::collapse(expanded);
                } else {
                    close();
                }
            });
            let invalid_hits =
                computed(move || hits.with(|raw| !open_deveco_core::valid_hit_condition(raw)));
            let save_point = point.clone();
            let retry_point = point.clone();
            let runtime_point = point.clone();
            let save = move || {
                if expanded.get_untracked().is_some() || invalid_hits.get_untracked() {
                    return;
                }
                let updated = apply_condition_draft(
                    &save_point,
                    &cond.get_untracked(),
                    &hits.get_untracked(),
                    &log.get_untracked(),
                    enabled.get_untracked(),
                    suspend.get_untracked(),
                    temporary.get_untracked(),
                );
                store::update_single_breakpoint(updated);
                close();
            };
            let retry = move || {
                if expanded.get_untracked().is_some() || invalid_hits.get_untracked() {
                    return;
                }
                let updated = apply_condition_draft(
                    &retry_point,
                    &cond.get_untracked(),
                    &hits.get_untracked(),
                    &log.get_untracked(),
                    enabled.get_untracked(),
                    suspend.get_untracked(),
                    temporary.get_untracked(),
                );
                store::update_single_breakpoint(updated.clone());
                store::retry_breakpoint(&updated);
            };
            let runtime = computed(move || {
                let mut probe = runtime_point.clone();
                probe.enabled = enabled.get();
                store::breakpoint_runtime_status(&probe)
            });
            let more = move || {
                let updated = apply_condition_draft(
                    &point,
                    &cond.get_untracked(),
                    &hits.get_untracked(),
                    &log.get_untracked(),
                    enabled.get_untracked(),
                    suspend.get_untracked(),
                    temporary.get_untracked(),
                );
                crate::windows::breakpoints::edit_draft(updated);
                slot.set(None);
            };
            let shortcut_more = more.clone();
            nsh_core::element::on_key_with(
                "mod+shift+f8",
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    over_focused: nsh_core::keymap::OverFocused::Always,
                    ..Default::default()
                },
                move |_| shortcut_more(),
            );
            let submit = save.clone();
            let submit_hits = save.clone();
            let submit_log = save.clone();
            let file_label = draft
                .point
                .file
                .file_name()
                .map(|n| format!("{}:{}", n.to_string_lossy(), draft.point.line))
                .unwrap_or_else(|| format!(":{}", draft.point.line));
            let shortcut = crate::controls::command_shortcut_label("debugger.view");
            let panel = view()
                .test_id("breakpoint-condition-popover")
                .disabled(editing)
                .accessibility_elements_hidden(editing)
                .pointer_events(move || {
                    if editing() {
                        PointerEvents::None
                    } else {
                        PointerEvents::Auto
                    }
                })
                .w(px(320.))
                .p_2p5()
                .flex_col()
                .gap_2()
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            text(file_label)
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(
                            crate::controls::button()
                                .accessibility_label(tr("debugger.cancel"))
                                .on_press(close)
                                .w(px(20.))
                                .h(px(20.))
                                .items_center()
                                .justify_center()
                                .rounded(px(3.))
                                .hover(|s| s.bg(|| theme().accent))
                                .child(lucide_icon(Lucide::X, 12., || {
                                    color(theme().muted_foreground)
                                })),
                        ),
                )
                .child(when(
                    move || !matches!(runtime.get(), BreakpointRuntimeStatus::Idle),
                    move || {
                        let retry_btn = retry.clone();
                        dynamic(move || {
                            let st = runtime.get();
                            let heading = store::breakpoint_status_label(&st).unwrap_or_default();
                            let detail = store::breakpoint_status_detail(&st).unwrap_or_default();
                            let can_retry = matches!(
                                st,
                                BreakpointRuntimeStatus::Failed { .. }
                                    | BreakpointRuntimeStatus::Unverified { .. }
                            );
                            let (accent, badge_icon) = match &st {
                                BreakpointRuntimeStatus::Failed { .. } => {
                                    (theme().destructive, Lucide::CircleX)
                                }
                                BreakpointRuntimeStatus::Unverified { .. } => {
                                    (crate::theme::warning(), Lucide::TriangleExclamationPoint)
                                }
                                BreakpointRuntimeStatus::Verified { .. } => {
                                    (crate::theme::success(), Lucide::CircleCheck)
                                }
                                BreakpointRuntimeStatus::Pending => {
                                    (crate::theme::link(), Lucide::Clock)
                                }
                                BreakpointRuntimeStatus::Disabled => {
                                    (theme().muted_foreground, Lucide::CircleSlash)
                                }
                                BreakpointRuntimeStatus::Idle => {
                                    (theme().border, Lucide::CircleDot)
                                }
                            };
                            let has_detail = !detail.is_empty();
                            view()
                                .test_id("bp-popover-status")
                                .w_full()
                                .px_2()
                                .py_1()
                                .flex_col()
                                .gap_1()
                                .rounded(px(4.))
                                .border_1()
                                .border_color(move || accent.opacity(0.45))
                                .bg(move || accent.opacity(0.10))
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap_1p5()
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap_1()
                                                .min_w(px(0.))
                                                .flex_1()
                                                .child(lucide_icon(badge_icon, 12.5, move || {
                                                    color(accent)
                                                }))
                                                .child(
                                                    text(heading)
                                                        .text_size(px(11.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .truncate(),
                                                ),
                                        )
                                        .child(when(move || can_retry, {
                                            let retry_btn = retry_btn.clone();
                                            move || {
                                                secondary_button(
                                                    tr("debugger.retry"),
                                                    retry_btn.clone(),
                                                )
                                                .test_id("bp-popover-retry")
                                                .disabled(move || invalid_hits.get())
                                            }
                                        })),
                                )
                                .child(when(move || has_detail, {
                                    let detail = detail.clone();
                                    move || {
                                        text(detail.clone())
                                            .text_size(px(11.))
                                            .text_color(|| theme().muted_foreground)
                                    }
                                }))
                        })
                    },
                ))
                .child(
                    view()
                        .w_full()
                        .flex_col()
                        .gap_1()
                        .child(
                            crate::controls::option_checkbox(
                                "debugger.enabled",
                                move || enabled.get(),
                                move |value| enabled.set(value),
                            )
                            .test_id("bp-popover-enabled"),
                        )
                        .child(
                            crate::controls::option_checkbox(
                                "debugger.suspend_all_none",
                                move || suspend.get(),
                                move |value| suspend.set(value),
                            )
                            .test_id("bp-popover-suspend"),
                        )
                        .child(
                            crate::controls::option_checkbox(
                                "debugger.remove_once_hit",
                                move || temporary.get(),
                                move |value| temporary.set(value),
                            )
                            .test_id("bp-popover-remove-once"),
                        ),
                )
                .child(expression::field(
                    cond,
                    expanded,
                    true,
                    "debugger.condition",
                    submit,
                ))
                .child(
                    text_field()
                        .w_full()
                        .test_id("bp-popover-hits")
                        .label(tr("debugger.hits"))
                        .style_when(
                            move || invalid_hits.get(),
                            |s| s.border_color(|| theme().destructive),
                        )
                        .placeholder(tr_string("debugger.hits"))
                        .value(move || hits.get())
                        .on_change(move |v: &str| hits.set(v.to_owned()))
                        .on_submit(move |_: &str| submit_hits()),
                )
                .child(when(
                    move || invalid_hits.get(),
                    || {
                        text(tr("debugger.invalid"))
                            .test_id("bp-hits-invalid")
                            .text_size(px(12.))
                            .text_color(|| theme().destructive)
                    },
                ))
                .child(expression::field(
                    log,
                    expanded,
                    false,
                    "debugger.evaluate_and_log",
                    submit_log,
                ))
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(
                                    secondary_button(tr("debugger.more"), more)
                                        .test_id("bp-popover-more"),
                                )
                                .child(
                                    text(shortcut)
                                        .test_id("bp-popover-more-shortcut")
                                        .text_size(px(11.))
                                        .text_color(|| theme().muted_foreground),
                                ),
                        )
                        .child(view().flex_1())
                        .child(secondary_button(tr("debugger.cancel"), close))
                        .child(
                            primary_button(tr("debugger.done"), save)
                                .disabled(move || invalid_hits.get()),
                        ),
                );
            view()
                .child(panel)
                .child(expression::editor(expanded))
                .into_element()
        }))
}

pub(crate) fn font_features(on: bool) -> nsh_core::FontFeatureSettings {
    nsh_core::FontFeatureSettings::new(&[(*b"liga", on as u32), (*b"calt", on as u32)])
        .expect("valid OpenType features")
}

fn editor_test_id(group: GroupId) -> String {
    match group.index() {
        0 => "workspace-editor".into(),
        1 => "split-editor".into(),
        other => format!("pane{other}-editor"),
    }
}

fn code_editor_pane(
    group: GroupId,
    cursor: Signal<TextPosition>,
    markdown: Option<super::markdown::ScrollSync>,
) -> impl IntoElement {
    cursor.set(TextPosition::default());
    let target = EditorTarget::from_group(group);
    plugins::annotations::watch_group(group);
    plugins::banners::watch_pane(group);
    let active = move || store::focused_group() == group;
    let editor_ref = target.mount();
    let restore_cursor = store::pane_cursor(group);
    let restore_path = store::pane_path(group);
    let restore_ref = editor_ref;
    effect(move || {
        let (line, column) = restore_cursor;
        let restore_path = restore_path.clone();
        crate::projects::after_render(move || {
            if let Some(api) = restore_ref.api::<EditorApi>() {
                api.set_selections(vec![nsh_base::editor::EditorSelection::caret(
                    EditorPosition::new(line, column),
                )]);
                if let Some(path) = restore_path
                    && let Some((x, y)) = store::pane_scroll_offset(group, &path)
                {
                    api.set_scroll_offset(point(px(x), px(y)));
                }
            }
        });
    });
    let mounted_path = store::pane_path(group);
    let source = computed(move || store::pane_content(group));
    let path = computed(move || store::pane_path(group));
    let suggestions = computed(move || store::ai::edit::blocks(group, source, path));
    let questions = computed(move || store::ai::question::blocks(group, source, path));
    let focused = super::find::source_focus(target);
    let focus = move |active| {
        focused.set(active);
        if active {
            crate::store::dock::set_active_tool(None);
            crate::store::dock::collapse_unpinned_tools();
        }
        crate::controls::viewport::InputFocus::Source(editor_ref).changed(active);
    };
    let key_revision = super::smart::bind(target, focused);
    super::smart::fold_defaults(target);
    reveal_on_keyboard(target, focused);
    effect(move || {
        if !focused.get() {
            return;
        }
        let redo_keys: &[(&str, bool)] = if apple_keys() {
            &[("mod+z", false), ("mod+shift+z", true)]
        } else {
            &[("mod+z", false), ("mod+shift+z", true), ("mod+y", true)]
        };
        for (key, redo) in redo_keys.iter().copied() {
            if store::editor_history_available(redo) {
                nsh_core::element::on_key_with(
                    key,
                    nsh_core::element::KeyOptions {
                        when: nsh_core::keymap::When::Always,
                        over_focused: nsh_core::keymap::OverFocused::Always,
                        ..Default::default()
                    },
                    move |_| {
                        if !crate::modals::is_open() {
                            if redo {
                                store::redo_plugin_workspace_edit();
                            } else {
                                store::undo_plugin_workspace_edit();
                            }
                        }
                    },
                );
            }
        }
    });
    // The parser sees normalized editor text, including in BOM/CRLF files.
    let display = computed(move || store::format::display(source.get()));
    let diagnostics = computed(move || {
        let level = path
            .get()
            .map(|path| super::inspection::highlight_level(&path))
            .unwrap_or_default();
        super::inspection::filter_diagnostics(store::pane_diagnostics(group), level)
    });
    let search_matches = computed(move || {
        super::find::query(target)
            .map(|search| super::overview::search_matches(&display.get(), &search))
            .unwrap_or_default()
    });
    let ruler_markers = computed(move || {
        let text = display.get();
        let diagnostics = super::inspection::visual_diagnostics(&diagnostics.get());
        let search = search_matches.get();
        let bookmarks = store::navigation::bookmarks(group);
        let info = store::git::editor_info(group);
        super::overview::markers(&text, &diagnostics, &search, &bookmarks, &info.changes)
    });
    let syntax_viewport = signal((0, 127));
    let syntax = target.syntax(display, syntax_viewport);
    let simplified = computed(move || store::banners::simplified(group));
    let typography = super::typography::editor_typography();
    let todo = computed(move || {
        let bold_weight = typography.get().1;
        path.get()
            .map(|file| todo_decorations(&file, &display.get(), bold_weight))
            .unwrap_or_default()
    });
    let coverage = store::coverage_decorations(group);
    let hypium = store::testing::decorations(group);
    let debug_marks = computed(move || {
        (
            store::pane_points_with_status(group),
            store::pane_debug_paused_line(group),
        )
    });
    let gutter = super::gutter::Layout::new(group, move || {
        debug_marks.with(|(points, _)| !points.is_empty())
    });
    let jump_ref = editor_ref;
    let _jump_poll = set_interval(Duration::from_millis(80), move || {
        if active()
            && let Some((line, col, focus)) = store::take_editor_jump()
        {
            // A source location must never transfer focus to a hidden buffer.
            if group.is_primary() {
                if !super::manifest::apply_if_open() {
                    return;
                }
                plugins::show_source();
            }
            if !target.visible() {
                return;
            }
            store::set_editor_cursor_pos(line.saturating_add(1), col.saturating_add(1));
            if let Some(api) = jump_ref.api::<EditorApi>() {
                if focus {
                    api.focus();
                }
                api.scroll_to_line(line);
                api.set_selections(vec![EditorSelection::caret(EditorPosition::new(line, col))]);
            }
        }
    });
    let completions = stored(completion::Menu::default());
    let def_ref = editor_ref;
    let cond_popover = signal(None::<ConditionDraft>);
    let column_drag: Rc<RefCell<Option<EditorPosition>>> = Rc::new(RefCell::new(None));

    view()
        // NSH sends text-area context menus to the editor and gutter
        // menus to the containing view. Respect folding and both scroll axes.
        .on_context_menu(move |ev: &ContextMenuEvent| {
            target.focused();
            let Some(api) = editor_ref.api::<EditorApi>() else {
                return;
            };
            let range = api.visible_range();
            let mut handled_gutter = false;
            for line in range.start.line..=range.end.line {
                let pos = EditorPosition::new(line, 0);
                if api
                    .range_bounds(EditorRange::new(pos, pos))
                    .iter()
                    .any(|b| {
                        let bounds = b.page_bounds;
                        ev.page_position.y >= bounds.top()
                            && ev.page_position.y < bounds.bottom()
                            && ev.page_position.x < bounds.left() + api.scroll_offset().x
                    })
                {
                    use crate::controls::{FloatingMenuItem, show_floating_context_menu};
                    let mut items = store::cursor_floating_menu(line);
                    let bp = store::active_points()
                        .into_iter()
                        .find(|p| p.line == line + 1);
                    let pos = ev.page_position;
                    // Right-clicking an existing gutter breakpoint opens its
                    // inline editor directly; no intermediate menu is needed.
                    if let Some(bp) = bp {
                        cond_popover.set(Some(ConditionDraft {
                            point: bp,
                            x: pos.x.0,
                            y: pos.y.0,
                        }));
                        handled_gutter = true;
                        break;
                    }
                    if !items.is_empty() {
                        items.push(FloatingMenuItem::divider());
                    }
                    items.push(FloatingMenuItem::action(
                        Some(Lucide::CircleDot),
                        nsh_core::t!("debugger.line"),
                        None,
                        false,
                        move || store::toggle_breakpoint_at_line(line),
                    ));
                    items.push(FloatingMenuItem::action(
                        Some(Lucide::Bookmark),
                        nsh_core::t!("navigation.mark"),
                        None,
                        false,
                        move || {
                            store::set_editor_cursor(line, 0);
                            store::navigation::toggle_bookmark();
                        },
                    ));
                    items.push(FloatingMenuItem::action(
                        None,
                        nsh_core::t!("editor.soft_wrap"),
                        None,
                        false,
                        store::toggle_soft_wrap,
                    ));
                    items.push(FloatingMenuItem::divider());
                    items.extend(super::gutter::sticky_menu_items());
                    show_floating_context_menu(pos, items);
                    handled_gutter = true;
                    break;
                }
            }
            if !handled_gutter {
                let pos = api.selections().last().map(|s| s.head).unwrap_or_default();
                plugins::editor_menu_at(target, pos, ev.page_position);
            }
        })
        .on_mouse_leave(|_: &MouseEvent| store::leave_hover_tooltip())
        .relative()
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(super::find::bar(target))
        .font_feature_settings(font_features(false))
        .style_when(
            || store::editor_pref(|p| p.ligatures),
            |s| s.font_feature_settings(font_features(true)),
        )
        .child({
            let column_move_drag = Rc::clone(&column_drag);
            view()
                .relative()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .pl(px(super::gutter::WIDTH))
                .on_wheel(move |event: &nsh_core::WheelEvent| {
                    let delta = event.delta.points(px(32.)).y.0;
                    if (event.modifiers.ctrl || event.modifiers.cmd) && delta != 0. {
                        store::zoom_pane(group, if delta < 0. { 1 } else { -1 });
                    }
                })
                .on_mouse_move(move |event: &MouseEvent| {
                    if !store::column_selection_mode()
                        || event.pressed_button != Some(nsh_core::MouseButton::Left)
                    {
                        column_move_drag.borrow_mut().take();
                        return;
                    }
                    let Some(anchor) = *column_move_drag.borrow() else {
                        return;
                    };
                    let text = display.get_untracked();
                    let Some(head) = editor_ref.api::<EditorApi>().and_then(|api| {
                        super::editing::column_position(&api, &text, event.page_position)
                    }) else {
                        return;
                    };
                    let selections = super::editing::block_selections(anchor, head, &text);
                    let drag = Rc::clone(&column_move_drag);
                    crate::projects::after_render(move || {
                        if store::column_selection_mode()
                            && *drag.borrow() == Some(anchor)
                            && let Some(api) = editor_ref.api::<EditorApi>()
                        {
                            api.set_selections(selections);
                        }
                    });
                })
                .child(
                    editor()
                        .auto_focus(active() && store::focus_binding())
                        .line_numbers(|| {
                            store::editor_pref(|p| p.editor_options.general.line_numbers)
                        })
                        .active_line(|| {
                            store::editor_pref(|p| p.editor_options.general.active_line)
                        })
                        .indent_guides(|| {
                            store::editor_pref(|p| p.editor_options.general.indent_guides)
                        })
                        .show_whitespaces(|| {
                            store::editor_pref(|p| p.editor_options.general.whitespaces)
                        })
                        .rulers(move || {
                            store::editor_pref(|p| {
                                let general = p.editor_options.general;
                                if general.rulers {
                                    vec![u32::from(general.ruler_column)]
                                } else {
                                    Vec::new()
                                }
                            })
                        })
                        .scroll_beyond_last_line(move || {
                            nsh_base::editor::EditorScrollBeyond::from(store::editor_pref(|p| {
                                p.editor_options.general.scroll_beyond_last_line
                            }))
                        })
                        .folding(|| store::editor_pref(|p| p.editor_options.folding.enabled))
                        .auto_indent(|| {
                            store::editor_pref(|p| p.editor_options.smart_keys.smart_indent)
                        })
                        .auto_close(|| {
                            store::editor_pref(|p| {
                                p.editor_options.smart_keys.paired_brackets
                                    || p.editor_options.smart_keys.paired_quotes
                            })
                        })
                        .test_id(&editor_test_id(group))
                        .classes(crate::theme::editor_classes())
                        .styles(move || super::gutter::styles(store::git::annotated(), gutter))
                        .bg(|| crate::theme::role("editor-background"))
                        .text_color(|| crate::theme::role("editor-foreground"))
                        .font_family(|| {
                            store::editor_pref(|p| {
                                super::typography::editor_font_family(
                                    &p.editor_font,
                                    &p.fallback_font,
                                )
                            })
                        })
                        .pane_typography(group)
                        .tab_size(move || Some(store::format::tab_width(group)))
                        .hard_tabs(move || Some(!store::format::indent(group).1))
                        .read_only(move || store::format::locked(group))
                        .soft_wrap(move || store::pane_wrap(group))
                        .component_ref(&editor_ref)
                        .on_scroll(move |event: &nsh_base::editor::EditorEvent| {
                            if let nsh_base::editor::EditorEvent::Scroll(offset, _, _) = event
                                && let Some(path) = store::pane_path(group)
                            {
                                store::set_pane_scroll_offset(group, path, offset.x.0, offset.y.0);
                            }
                            if let Some(sync) = markdown {
                                sync.source_scrolled(event);
                            }
                        })
                        .search(move || super::find::query(target))
                        .on_search_change(move |r: &nsh_base::editor::EditorSearchResult| {
                            super::find::result(target, r)
                        })
                        .flex_1()
                        .w_full()
                        .h_full()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .value(move || Some(display.get()))
                        .language(move || {
                            Some(if simplified.get() {
                                SharedString::from("plaintext")
                            } else {
                                store::pane_language(group)
                            })
                        })
                        .diagnostics(move || to_editor_diagnostics(diagnostics.get()))
                        .decorations(move || {
                            let (breakpoints, paused_line) = debug_marks.get();
                            let mut decorations = coverage.get();
                            decorations.extend(hypium.get());
                            decorations.extend(to_editor_decorations_with_status(
                                breakpoints,
                                paused_line,
                            ));
                            if !simplified.get() {
                                decorations.extend(syntax.get());
                            }
                            decorations.extend(store::semantic_decorations(group));
                            decorations.extend(todo.get());
                            decorations.extend(plugins::annotations::decorations_for_weight(
                                group,
                                typography.get().1,
                            ));
                            decorations.extend(super::navigation::marks(group));
                            if active() {
                                decorations.extend(store::rename_ranges().into_iter().map(|r| {
                                    let pos =
                                        |p: TextPosition| EditorPosition::new(p.line, p.column);
                                    let mut mark = EditorDecoration::default();
                                    mark.range = EditorRange::new(pos(r.start), pos(r.end));
                                    mark.class = Some("bg-blue-500/20 underline".into());
                                    mark
                                }));
                            }
                            decorations.extend(store::git::decorations(group));
                            decorations
                                .extend(super::overview::search_decorations(&search_matches.get()));
                            decorations.extend(super::overview::diagnostic_decorations(
                                &super::inspection::visual_diagnostics(&diagnostics.get()),
                            ));
                            decorations.extend(hint_labels(group));
                            decorations.extend(inline_debug_labels(group));
                            decorations.extend(store::vision::decorations(group));
                            decorations
                        })
                        .blocks(move || {
                            let mut blocks = plugins::annotations::blocks_for(group);
                            blocks.extend(suggestions.get());
                            blocks.extend(questions.get());
                            blocks.extend(store::vision::blocks(group));
                            blocks.extend(crate::panels::testing::lenses(group));
                            blocks
                        })
                        .render_block(move |block| {
                            if block.id.starts_with("ai:") {
                                store::ai::edit::render(block)
                            } else if block.id.starts_with("aiq:") {
                                store::ai::question::render(block)
                            } else if block.id.starts_with("vision:") {
                                store::vision::render(group, block)
                            } else if block.id.starts_with("hypium:") {
                                crate::panels::testing::render_lens(block)
                            } else {
                                plugins::annotations::render_for(group, block)
                            }
                        })
                        .fold_ranges(move || {
                            Some(
                                store::pane_folds(group)
                                    .into_iter()
                                    .map(|range| {
                                        EditorFoldRange::new(range.start_line, range.end_line)
                                    })
                                    .collect(),
                            )
                        })
                        .completion(true)
                        .inline_completion_delay(750.)
                        .on_inline_completion_request(
                            move |req: &nsh_base::editor::EditorInlineCompletionRequest| {
                                store::ai::inline(target, req)
                            },
                        )
                        .completion_trigger_characters(vec![
                            ".".into(),
                            "@".into(),
                            "$".into(),
                            "\"".into(),
                            ":".into(),
                            "'".into(),
                            "(".into(),
                            "/".into(),
                            "-".into(),
                        ])
                        .accessibility_label(tr("editor.code_editor"))
                        .on_focus(move || {
                            focus(true);
                            target.focused();
                            if let Some(pos) = editor_ref
                                .api::<EditorApi>()
                                .and_then(|api| api.selections().last().map(|s| s.head))
                            {
                                cursor.set(TextPosition {
                                    line: pos.line,
                                    column: pos.column,
                                });
                                store::set_editor_cursor_pos(pos.line + 1, pos.column + 1);
                            }
                        })
                        .on_blur(move || focus(false))
                        .on_context_menu(move |event: &EditorContextMenuEvent| {
                            plugins::editor_menu(target, event);
                        })
                        .on_change(move |next: &SharedString| {
                            // NSH delivers edits on the following frame. A focus
                            // change must not drop them or redirect them.
                            if let Some(index) = target.index()
                                && store::tab_file_path(index) == mounted_path
                            {
                                let grew = next.len() > display.with_untracked(|s| s.len());
                                target.changed(None);
                                store::update_file_content(index, store::vision::edit(group, next));
                                if grew && focused.get_untracked() {
                                    completion::refresh(completions, target);
                                    store::request_auto_import(target, focused);
                                }
                            }
                        })
                        .on_text_press({
                            let drag = Rc::clone(&column_drag);
                            move |event: &EditorTextPressEvent| {
                                if store::column_selection_mode() && event.clicks <= 1 {
                                    *drag.borrow_mut() = Some(event.position);
                                } else {
                                    drag.borrow_mut().take();
                                }
                            }
                        })
                        .on_selection_change(move |selections: &Vec<EditorSelection>| {
                            target.changed(Some(selections));
                            key_revision.update(|n| *n += 1);
                            if let Some(primary) = selections.last() {
                                cursor.set(TextPosition {
                                    line: primary.head.line,
                                    column: primary.head.column,
                                });
                                if !active() {
                                    return;
                                }
                                store::vision::moved(group, primary.head);
                                store::set_editor_cursor_pos(
                                    primary.head.line.saturating_add(1),
                                    primary.head.column.saturating_add(1),
                                );
                                store::refresh_signature_help();
                            }
                        })
                        .on_code_action_request(move |req: &EditorCodeActionRequest| {
                            target.focused();
                            store::request_code_actions(TextRange {
                                start: TextPosition {
                                    line: req.range.start.line,
                                    column: req.range.start.column,
                                },
                                end: TextPosition {
                                    line: req.range.end.line,
                                    column: req.range.end.column,
                                },
                            });
                        })
                        .on_completion_request(move |req: &EditorCompletionRequest| {
                            completion::request(completions, target, req)
                        })
                        .on_completion_accept(
                            move |event: &nsh_base::editor::EditorCompletionAcceptEvent| {
                                completion::accept(completions, target, event)
                            },
                        )
                        .on_definition_request(move |req: &EditorDefinitionRequest| {
                            let hover = req.trigger == EditorDefinitionTrigger::Hover;
                            let (id, range) = (req.id, req.range);
                            if !hover {
                                target.focused();
                            }
                            store::pane_definition(
                                group,
                                req.position.line,
                                req.position.column,
                                !hover,
                                move |result| {
                                    if hover
                                        && result.is_some()
                                        && let Some(api) = def_ref.api::<EditorApi>()
                                    {
                                        api.present_definition_link(id, range);
                                    }
                                },
                            );
                        })
                        .on_hover(move |ev: &EditorHoverEvent| {
                            let diagnostics: Vec<String> = ev
                                .diagnostics
                                .iter()
                                .map(|d| d.message.to_string())
                                .collect();
                            store::request_pane_hover(
                                group,
                                ev.position.line,
                                ev.position.column,
                                &diagnostics,
                                ev.page_position.x.0,
                                ev.page_position.y.0,
                            );
                        })
                        .on_hover_end(store::leave_hover_tooltip)
                        .on_line_number_press(move |line0: &u32| {
                            target.focused();
                            let has_bp = store::active_points()
                                .iter()
                                .any(|p| p.line == line0.saturating_add(1));
                            match gutter_breakpoint_action(has_bp, crate::workbench::shift_held()) {
                                GutterBpAction::ToggleEnabled => {
                                    store::toggle_breakpoint_enabled_at_line(*line0);
                                }
                                GutterBpAction::TogglePresence => {
                                    store::toggle_breakpoint_at_line(*line0);
                                }
                            }
                        }),
                )
                .child(super::gutter::overlay(
                    gutter,
                    editor_ref,
                    focused,
                    syntax_viewport,
                    display,
                    ruler_markers,
                    cursor,
                ))
                .child(when(
                    move || !store::ai::edit::active(group) && !store::ai::question::active(group),
                    move || super::inspection::widget(group, diagnostics),
                ))
        })
        .child(when(
            move || cond_popover.with(|c| c.is_some()),
            move || condition_popover(cond_popover, target),
        ))
        .child(when(
            move || {
                active()
                    && store::signature_help().is_some()
                    && !store::editing_symbol()
                    && !store::showing_actions()
            },
            crate::modals::lsp::signature,
        ))
}

fn reveal_on_keyboard(target: EditorTarget, focused: Signal<bool>) {
    effect(move || {
        if focused.get() && nsh_core::element::keyboard_height().0 > 0. {
            crate::projects::after_render(move || {
                if focused.get_untracked()
                    && let Some((_, api)) = target.api()
                    && let Some(selection) = api.selections().first()
                {
                    api.reveal_position(selection.head, false);
                }
            });
        }
    });
}

#[cfg(test)]
mod empty_tests {
    use super::*;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;

    #[component]
    fn EmptyEditorHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        store::seed_plugin_editor();
        // A timer, unlike a button press, starts outside NSH's event batch.
        // The menu observes both disk conflicts and the active document.
        let _timer = set_timeout(Duration::from_millis(20), store::close_unmodified_tabs);
        view()
            .size_full()
            .flex_col()
            .child(when(
                || {
                    !store::disk_conflict_open()
                        && !store::encoding_conflict_open()
                        && store::active_file_index().is_none()
                },
                super::empty_editor,
            ))
            .child(when(store::navigation::recent_locations_open, || {
                text("locations open")
            }))
    }

    #[test]
    fn shortcuts_fit_after_resize_and_dispatch_workbench_actions() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<EmptyEditorHarness>());
        config.viewport = Size::new(px(260.), px(150.));
        let mut app = Headless::start(config).unwrap();
        let id = "id:empty-editor.navigation.recent_locations";
        app.wait_for("id:empty-editor.placeholder")?;
        assert!(app.screen().layout(id)?.is_none());
        app.set_viewport(Size::new(px(620.), px(420.)))?;
        app.wait_for(id)?;
        assert!(!app.screen().layout(id)?.unwrap().clipped);
        app.press(id)?;
        app.wait_for("locations open")
    }
}

#[cfg(test)]
mod debug_gutter_tests {
    use super::*;

    #[component]
    fn ConditionEditor() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        // The source focus guard requires a real, visible text document.
        store::seed_plugin_editor_arkts("let x = 1;");
        let slot = signal(None::<ConditionDraft>);
        let source = EditorTarget::Primary.mount();
        let focused = signal(false);
        view()
            .size_full()
            .flex_col()
            .child(crate::modals::tests::shortcut_probe())
            .child(crate::controls::secondary_button(
                "Edit condition",
                move || {
                    slot.set(Some(ConditionDraft {
                        point: open_deveco_core::SourceBreakpoint {
                            file: "main.ets".into(),
                            line: 1,
                            ..Default::default()
                        },
                        x: 40.,
                        y: 100.,
                    }));
                },
            ))
            .child(text(|| {
                let points = store::all_breakpoints();
                format!(
                    "Hit count {:?}",
                    points.first().and_then(|p| p.hit_condition.as_ref())
                )
            }))
            .child(text(|| {
                let points = store::all_breakpoints();
                let first = points.first();
                format!(
                    "Saved {:?} {:?}",
                    first.and_then(|p| p.condition.as_deref()),
                    first.and_then(|p| p.log_message.as_deref()),
                )
            }))
            .child(text(move || format!("Source focused {}", focused.get())))
            .child(
                editor()
                    .component_ref(&source)
                    .w_full()
                    .h(px(90.))
                    .on_focus(move || focused.set(true))
                    .on_blur(move || focused.set(false)),
            )
            .child(when(
                move || slot.with(Option::is_some),
                move || condition_popover(slot, EditorTarget::Primary),
            ))
    }

    fn app() -> nsh_testing::Headless {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ConditionEditor>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(900.), px(680.));
        nsh_testing::Headless::start(config).unwrap()
    }

    #[test]
    fn shift_enter_and_escape_preserve_the_breakpoint_field_and_source_focus() -> Result<(), String>
    {
        use crate::modals::tests::{check_blocked, check_released};
        let mut app = app();
        app.wait_for("Edit condition")?;
        app.press("Edit condition")?;
        app.wait_for("id:bp-popover-condition")?;
        for field in ["condition", "log"] {
            let input = format!("id:bp-popover-{field}");
            if field == "log" {
                app.type_text(&input, "value")?;
            }
            check_blocked(&mut app)?;
            app.press_key("shift+enter")?;
            let child = "id:bp-popover-multiline";
            app.wait_for(child)?;
            assert!(!app.screen().enabled("id:bp-popover-hits")?);
            check_blocked(&mut app)?;
            app.press_key("a")?;
            app.press_key("enter")?;
            app.press_key("b")?;
            let edited = app.screen().input_text(child)?.unwrap().to_owned();
            assert!(edited.contains("a\nb"), "{edited:?}");
            app.press_key("escape")?;
            app.wait_for_gone(child, Duration::from_secs(1))?;
            check_blocked(&mut app)?;
            assert!(app.screen().enabled(&input)?);
            // The restored field owns Shift+Enter again without a click.
            app.press_key("shift+enter")?;
            app.wait_for(child)?;
            assert_eq!(app.screen().input_text(child)?, Some(edited.as_str()));
            app.press("id:bp-popover-collapse")?;
            app.wait_for_gone(child, Duration::from_secs(1))?;
            app.press(&format!("{input}-expand"))?;
            app.wait_for(child)?;
            app.press_key("escape")?;
            app.wait_for_gone(child, Duration::from_secs(1))?;
            check_blocked(&mut app)?;
        }
        app.press_key("escape")?;
        app.wait_for("Source focused true")?;
        app.wait_for("Saved None None")?;
        check_released(&mut app)
    }

    #[test]
    fn enter_in_a_collapsed_expression_commits_the_multiline_draft() -> Result<(), String> {
        let mut app = app();
        app.wait_for("Edit condition")?;
        app.press("Edit condition")?;
        app.wait_for("id:bp-popover-condition")?;
        app.press_key("shift+enter")?;
        app.wait_for("id:bp-popover-multiline")?;
        app.type_text("id:bp-popover-multiline", "x &&\ny")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:bp-popover-multiline", Duration::from_secs(1))?;
        app.press_key("enter")?;
        app.wait_for(r#"Saved Some("x &&\ny") None"#)?;
        app.wait_for("Source focused true")?;
        crate::modals::tests::check_released(&mut app)
    }

    #[test]
    fn condition_inputs_keep_their_own_submit_and_escape_shortcuts() -> Result<(), String> {
        use crate::modals::tests::{check_blocked, check_released};
        let mut app = app();
        app.wait_for("Edit condition")?;
        app.press("Edit condition")?;
        app.wait_for("id:bp-popover-condition")?;
        app.type_text("id:bp-popover-condition", "n > 1")?;
        check_blocked(&mut app)?;
        app.type_text("id:bp-popover-log", "note")?;
        check_blocked(&mut app)?;
        app.press_key("escape")?;
        app.wait_for("Hit count None")?;
        app.wait_for("Guard false hits 0")?;
        app.press("Edit condition")?;
        app.wait_for("id:bp-popover-hits")?;
        app.type_text("id:bp-popover-hits", "0")?;
        app.submit("id:bp-popover-hits")?;
        app.wait_for("Enter a positive hit count.")?;
        assert!(!app.screen().enabled("Done")?);
        app.clear("id:bp-popover-hits")?;
        app.type_text("id:bp-popover-hits", "2")?;
        app.wait_for_gone("Enter a positive hit count.", Duration::from_secs(1))?;
        check_blocked(&mut app)?;
        app.submit("id:bp-popover-hits")?;
        app.wait_for("Hit count Some(\"2\")")?;
        check_released(&mut app)
    }

    #[test]
    fn shift_click_toggles_enabled_only_when_breakpoint_exists() {
        assert_eq!(
            gutter_breakpoint_action(true, true),
            GutterBpAction::ToggleEnabled
        );
        assert_eq!(
            gutter_breakpoint_action(true, false),
            GutterBpAction::TogglePresence
        );
        assert_eq!(
            gutter_breakpoint_action(false, true),
            GutterBpAction::TogglePresence
        );
    }
    #[test]
    fn condition_draft_preserves_explicit_suspend_and_numeric_fields() {
        let point = open_deveco_core::SourceBreakpoint {
            enabled: true,
            ..Default::default()
        };
        let updated =
            apply_condition_draft(&point, " n > 1 ", " 2 ", " x={x} ", false, false, true);
        assert!(!updated.enabled && updated.temporary);
        assert_eq!(updated.condition.as_deref(), Some("n > 1"));
        assert_eq!(updated.hit_condition.as_deref(), Some("2"));
        assert_eq!(updated.log_message.as_deref(), Some("x={x}"));
        assert_eq!(updated.suspend, Some(false));
        let unchanged = apply_condition_draft(&point, "", "", "", true, true, false);
        assert_eq!(unchanged.suspend, None);
        assert!(unchanged.condition.is_none() && unchanged.hit_condition.is_none());
    }

    #[component]
    fn ConditionMore() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        store::seed_plugin_editor_arkts("let x = 1;");
        let slot = signal(None::<ConditionDraft>);
        view()
            .size_full()
            .flex_col()
            .child(crate::controls::secondary_button(
                "Edit condition",
                move || {
                    slot.set(Some(ConditionDraft {
                        point: open_deveco_core::SourceBreakpoint {
                            file: "main.ets".into(),
                            line: 1,
                            ..Default::default()
                        },
                        x: 40.,
                        y: 100.,
                    }));
                },
            ))
            .child(text(|| {
                format!(
                    "Stored {:?}",
                    store::all_breakpoints().first().map(|p| (
                        p.enabled,
                        p.temporary,
                        p.condition.clone(),
                        p.suspend
                    ))
                )
            }))
            .child(when(
                move || slot.with(Option::is_some),
                move || condition_popover(slot, EditorTarget::Primary),
            ))
            .child(crate::windows::breakpoints::window())
    }

    #[test]
    fn inline_breakpoint_more_injects_unsaved_draft_into_dialog() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ConditionMore>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(1000.), px(700.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Edit condition")?;
        app.wait_for("Stored None")?;
        app.press("Edit condition")?;
        app.wait_for("id:bp-popover-condition")?;
        assert!(app.screen().enabled("id:bp-popover-enabled")?);
        app.press("id:bp-popover-enabled")?;
        app.press("id:bp-popover-suspend")?;
        app.press("id:bp-popover-remove-once")?;
        app.type_text("id:bp-popover-condition", "count > 5")?;
        app.type_text("id:bp-popover-hits", "2")?;
        app.type_text("id:bp-popover-log", "x={x}")?;
        app.press("id:bp-popover-more")?;
        app.wait_for("id:debugger.condition")?;
        assert_eq!(
            app.screen().input_text("id:debugger.condition")?,
            Some("count > 5")
        );
        assert_eq!(app.screen().input_text("id:debugger.hits")?, Some("2"));
        assert_eq!(app.screen().input_text("id:debugger.log")?, Some("x={x}"));
        // Opening More must not commit the draft before Done.
        app.wait_for("Stored None")?;
        app.press("id:debugger.done")?;
        app.wait_for(r#"Stored Some((false, true, Some("count > 5"), Some(false)))"#)
    }

    #[derive(Default)]
    struct MockMigrationProject {
        saved: std::sync::Mutex<
            std::collections::HashMap<std::path::PathBuf, open_deveco_core::DebugBreakpoints>,
        >,
        todo_files: std::sync::Mutex<Vec<std::path::PathBuf>>,
        workspace_files: std::sync::Mutex<Vec<open_deveco_core::ProjectTreeItem>>,
        workspace_changes: std::sync::Mutex<Option<Vec<std::path::PathBuf>>>,
    }

    impl MockMigrationProject {
        fn scan_todo_matches(
            path: &std::path::Path,
            content: &str,
            patterns: &[open_deveco_core::TodoPattern],
        ) -> Vec<open_deveco_core::TodoMatch> {
            let compiled = patterns
                .iter()
                .filter_map(|pat| {
                    let trimmed = pat.pattern.trim();
                    let expr = if pat.regex {
                        trimmed.to_owned()
                    } else {
                        let word = |c: char| c.is_alphanumeric() || c == '_';
                        let lead = trimmed.chars().next().is_some_and(word);
                        let tail = trimmed.chars().next_back().is_some_and(word);
                        format!(
                            "(?i){}{}{}",
                            if lead { r"\b" } else { "" },
                            regex::escape(trimmed),
                            if tail { r"\b" } else { "" },
                        )
                    };
                    regex::Regex::new(&expr).ok().map(|re| (&pat.name, re))
                })
                .collect::<Vec<_>>();
            let mut out = Vec::new();
            for (line_idx, line) in content.lines().enumerate() {
                let mut candidates = Vec::new();
                for (rule_idx, (_, re)) in compiled.iter().enumerate() {
                    for m in re.find_iter(line) {
                        if m.start() != m.end() {
                            candidates.push((m.start(), m.end(), rule_idx));
                        }
                    }
                }
                candidates.sort_by_key(|&(start, end, rule_idx)| (start, rule_idx, end));
                let mut deduped: Vec<(usize, usize, usize)> = Vec::with_capacity(candidates.len());
                for span in candidates {
                    let dominated = deduped.iter().any(|&(prev_start, prev_end, _)| {
                        (prev_start == span.0 && prev_end == span.1)
                            || (prev_start <= span.0
                                && span.1 <= prev_end
                                && !line[prev_start..span.0].chars().any(char::is_whitespace))
                    });
                    if !dominated {
                        deduped.push(span);
                    }
                }
                for (i, &(start, _, rule_idx)) in deduped.iter().enumerate() {
                    let next_start = deduped[i + 1..]
                        .iter()
                        .find(|&&(other_start, _, _)| other_start > start)
                        .map_or(line.len(), |&(other_start, _, _)| other_start);
                    let col = line[..start].encode_utf16().count() as u32 + 1;
                    out.push(open_deveco_core::TodoMatch {
                        path: path.to_path_buf(),
                        line: line_idx as u32 + 1,
                        column: col,
                        name: compiled[rule_idx].0.clone(),
                        text: line[start..next_start].trim().to_owned(),
                    });
                }
            }
            out
        }
    }

    impl open_deveco_core::ProjectService for MockMigrationProject {
        fn name(&self) -> &'static str {
            "mock-migration-project"
        }

        fn detect_project(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            Ok(open_deveco_core::ProjectInfo {
                arkui_x: None,
                root: root.to_path_buf(),
                name: root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("proj")
                    .into(),
                bundle_name: Some("com.example.demo".into()),
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }

        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }

        fn save_recent_project(
            &self,
            _: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn list_project_files(
            &self,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            Ok(self.workspace_files.lock().unwrap().clone())
        }

        fn write_project_file(
            &self,
            path: &std::path::Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<()> {
            std::fs::write(path, content)
                .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))
        }

        fn read_project_file(
            &self,
            path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<String> {
            std::fs::read_to_string(path)
                .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))
        }

        fn rename_project_file(
            &self,
            old: &std::path::Path,
            new: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            std::fs::rename(old, new)
                .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))
        }

        fn create_project_entry(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
            _: bool,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn delete_project_entry(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn index_resources(
            &self,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }

        fn extract_outline(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }

        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }

        fn save_toolchain_settings(
            &self,
            _: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }

        fn save_ui_locale(&self, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }

        fn save_log_level(
            &self,
            _: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }

        fn watch_workspace(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn take_workspace_changed(&self) -> bool {
            false
        }

        fn take_workspace_changes(&self) -> Option<Vec<std::path::PathBuf>> {
            self.workspace_changes.lock().unwrap().take()
        }

        fn resolve_resource(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }

        fn load_breakpoints(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::DebugBreakpoints> {
            let key = open_deveco_core::path::normalize_workspace_path(root);
            Ok(self
                .saved
                .lock()
                .unwrap()
                .get(&key)
                .cloned()
                .unwrap_or_default())
        }

        fn save_breakpoints(
            &self,
            root: &std::path::Path,
            state: &open_deveco_core::DebugBreakpoints,
        ) -> open_deveco_core::CoreResult<()> {
            let key = open_deveco_core::path::normalize_workspace_path(root);
            self.saved.lock().unwrap().insert(key, state.clone());
            Ok(())
        }

        fn save_preferences(
            &self,
            _: &open_deveco_core::IdePreferences,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn scan_todo_patterns(
            &self,
            path: &std::path::Path,
            is_file: bool,
            patterns: &[open_deveco_core::TodoPattern],
            _: bool,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::TodoMatch>> {
            let files = if is_file {
                vec![path.to_path_buf()]
            } else {
                self.todo_files.lock().unwrap().clone()
            };
            let mut matches = Vec::new();
            for file in files {
                let text = std::fs::read_to_string(&file)
                    .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))?;
                matches.extend(Self::scan_todo_matches(&file, &text, patterns));
            }
            Ok(matches)
        }

        fn scan_todo_buffer(
            &self,
            path: &std::path::Path,
            text: &str,
            patterns: &[open_deveco_core::TodoPattern],
            _: bool,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::TodoMatch>> {
            Ok(Self::scan_todo_matches(path, text, patterns))
        }
    }

    #[derive(Default)]
    struct MockMigrationDap {
        rev: std::sync::atomic::AtomicU64,
        started: std::sync::Mutex<Vec<Vec<open_deveco_core::SourceBreakpoint>>>,
        updates:
            std::sync::Mutex<Vec<(std::path::PathBuf, Vec<open_deveco_core::SourceBreakpoint>)>>,
    }

    impl open_deveco_core::DapService for MockMigrationDap {
        fn name(&self) -> &'static str {
            "mock-dap-259"
        }

        fn start_session(
            &self,
            config: open_deveco_core::DebugSessionConfig,
        ) -> open_deveco_core::CoreResult<open_deveco_core::DebugSessionHandle> {
            self.started
                .lock()
                .unwrap()
                .push(config.initial_breakpoints);
            Ok(open_deveco_core::DebugSessionHandle {
                session_id: "s-259-next".into(),
            })
        }

        fn stop_session(
            &self,
            _: &open_deveco_core::DebugSessionHandle,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn set_source_breakpoints(
            &self,
            _: &str,
            file: &std::path::Path,
            points: &[open_deveco_core::SourceBreakpoint],
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::SourceBreakpoint>> {
            self.updates
                .lock()
                .unwrap()
                .push((file.to_path_buf(), points.to_vec()));
            self.rev.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(points.to_vec())
        }

        fn snapshot(&self, session_id: &str) -> Option<open_deveco_core::DebugSessionSnapshot> {
            Some(open_deveco_core::DebugSessionSnapshot {
                session_id: session_id.into(),
                revision: self.rev.load(std::sync::atomic::Ordering::SeqCst),
                status: open_deveco_core::DebugSessionStatus::Running,
                ..Default::default()
            })
        }
    }

    #[derive(Clone)]
    struct MigrationCtx {
        root: std::path::PathBuf,
        index_path: std::path::PathBuf,
        other_path: std::path::PathBuf,
        dap: std::sync::Arc<MockMigrationDap>,
    }

    static MIGRATION_CTX: std::sync::Mutex<Option<MigrationCtx>> = std::sync::Mutex::new(None);

    #[component]
    fn EditorMigrationHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        let ctx = MIGRATION_CTX.lock().unwrap().clone().unwrap();
        let points = vec![
            open_deveco_core::SourceBreakpoint {
                file: ctx.index_path.clone(),
                line: 3,
                condition: Some("n > 0".into()),
                log_message: Some("t={n}".into()),
                enabled: true,
                verified: true,
                ..Default::default()
            },
            open_deveco_core::SourceBreakpoint {
                file: ctx.other_path.clone(),
                line: 2,
                enabled: true,
                verified: true,
                ..Default::default()
            },
        ];
        store::seed_breakpoint_migration_fixture(
            ctx.root.clone(),
            vec![
                (ctx.index_path.clone(), "alpha\nbeta\ntarget()\nomega\n"),
                (ctx.other_path.clone(), "x\ny\n"),
            ],
            points,
            Some(open_deveco_core::DebugSessionSnapshot {
                session_id: "s-259".into(),
                revision: 0,
                status: open_deveco_core::DebugSessionStatus::Running,
                ..Default::default()
            }),
        );
        crate::workbench::apply_keymap(open_deveco_core::KeymapSettings::default());
        crate::workbench::bind(false);
        let index_match = ctx.index_path.clone();
        let other_match = ctx.other_path.clone();
        let launch_dap = std::sync::Arc::clone(&ctx.dap);
        let saved_count = signal(0usize);
        let started_count = signal(0usize);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(crate::controls::secondary_button("Focus Editor", || {
                        if let Some((_, api)) = EditorTarget::Primary.api() {
                            api.focus();
                        }
                    }))
                    .child(crate::controls::secondary_button("Focus Start", || {
                        if let Some((_, api)) = EditorTarget::Primary.api() {
                            api.focus();
                            let pos = EditorPosition::new(0, 0);
                            api.set_selections(vec![EditorSelection::new(pos, pos)]);
                        }
                    }))
                    .child(crate::controls::secondary_button(
                        "Select Target Line",
                        || {
                            if let Some((_, api)) = EditorTarget::Primary.api() {
                                let target_line = store::active_content()
                                    .split('\n')
                                    .position(|line| line.trim() == "target()")
                                    .unwrap_or(0)
                                    as u32;
                                api.focus();
                                api.set_selections(vec![EditorSelection::new(
                                    EditorPosition::new(target_line, 0),
                                    EditorPosition::new(target_line + 1, 0),
                                )]);
                            }
                        },
                    ))
                    .child(crate::controls::secondary_button("Save File", move || {
                        store::save_active_file();
                        saved_count.update(|n| *n += 1);
                    }))
                    .child(crate::controls::secondary_button(
                        "View Breakpoints",
                        crate::windows::breakpoints::open,
                    ))
                    .child(crate::controls::secondary_button(
                        "Launch Mock Session",
                        move || {
                            use open_deveco_core::DapService;
                            let _ = launch_dap.start_session(store::test_session_config());
                            started_count.update(|n| *n += 1);
                        },
                    )),
            )
            .child(text(move || {
                format!(
                    "SavedCount {} StartedCount {}",
                    saved_count.get(),
                    started_count.get()
                )
            }))
            .child(text(move || {
                let all = store::all_breakpoints();
                let entry: Vec<u32> = all
                    .iter()
                    .filter(|p| p.file == index_match)
                    .map(|p| p.line)
                    .collect();
                let other: Vec<u32> = all
                    .iter()
                    .filter(|p| p.file == other_match)
                    .map(|p| p.line)
                    .collect();
                format!("BP lines {entry:?} other {other:?}")
            }))
            .child(text(|| {
                let lines: Vec<u32> = to_editor_decorations(store::active_points(), None)
                    .into_iter()
                    .map(|d| d.range.start.line)
                    .collect();
                format!("Decos {lines:?}")
            }))
            .child(text(|| {
                format!(
                    "DapRev {}",
                    store::read_debug(|s| s.revision).unwrap_or_default()
                )
            }))
            .child(text(|| {
                format!(
                    "LastLog {}",
                    store::debug_console_logs()
                        .last()
                        .map(|s| s.as_str())
                        .unwrap_or("")
                )
            }))
            .child(crate::editor::editor_pane())
            .child(crate::windows::breakpoints::window())
    }

    #[test]
    fn editor_typing_undo_redo_and_deleted_line_migrate_breakpoints_gutter_dialog_and_dap()
    -> Result<(), String> {
        use crate::services::{app_services, set_app_services};
        use open_deveco_core::{AppServices, ProjectService};
        use std::sync::Arc;

        struct Restore(AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
                *MIGRATION_CTX.lock().unwrap() = None;
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        let index_path = root.join("Index.ets");
        let other_path = root.join("Other.ets");
        std::fs::write(&index_path, "alpha\nbeta\ntarget()\nomega\n").unwrap();
        std::fs::write(&other_path, "x\ny\n").unwrap();

        let original = app_services();
        let _restore = Restore(original.clone());
        let project = Arc::new(MockMigrationProject::default());
        let dap = Arc::new(MockMigrationDap::default());
        set_app_services(AppServices {
            project: project.clone(),
            dap: dap.clone(),
            ..original
        });

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            project.saved.lock().unwrap().clear();
            dap.started.lock().unwrap().clear();
            dap.updates.lock().unwrap().clear();
            dap.rev.store(0, std::sync::atomic::Ordering::SeqCst);
            std::fs::write(&index_path, "alpha\nbeta\ntarget()\nomega\n").unwrap();

            *MIGRATION_CTX.lock().unwrap() = Some(MigrationCtx {
                root: root.clone(),
                index_path: index_path.clone(),
                other_path: other_path.clone(),
                dap: Arc::clone(&dap),
            });

            let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                EditorMigrationHarness,
            >());
            config.environment.os = nsh_core::platform::Os::Linux;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(1200.), px(780.));
            let mut app = nsh_testing::Headless::start(config).unwrap();
            let gone = Duration::from_secs(1);

            app.wait_for("id:workspace-editor")?;
            app.wait_for("BP lines [3] other [2]")?;
            app.wait_for("Decos [2]")?;

            // Insert a line above line 3 via real keyboard input.
            app.press("Focus Start")?;
            app.press_key("enter")?;
            app.wait_for("BP lines [4] other [2]")?;
            app.wait_for("Decos [3]")?;
            app.wait_for("DapRev 1")?;

            // Save file and verify Breakpoints window & persisted snapshot show line 4.
            app.press("Save File")?;
            app.wait_for("SavedCount 1 StartedCount 0")?;
            app.press("View Breakpoints")?;
            app.wait_for("id:debugger.point-0")?;
            app.wait_for("Index.ets:4")?;
            app.press("id:debugger.done")?;
            app.wait_for_gone("id:debugger.done", gone)?;
            assert_eq!(
                project.load_breakpoints(&root).unwrap().breakpoints[0].line,
                4
            );

            // Real editor Undo shifts breakpoint, gutter marker, and DAP back to line 3.
            app.press("Focus Editor")?;
            app.press_key("ctrl+z")?;
            app.wait_for("BP lines [3] other [2]")?;
            app.wait_for("Decos [2]")?;
            app.wait_for("DapRev 2")?;

            // Real editor Redo shifts breakpoint, gutter marker, and DAP forward to line 4.
            app.press_key("ctrl+shift+z")?;
            app.wait_for("BP lines [4] other [2]")?;
            app.wait_for("Decos [3]")?;
            app.wait_for("DapRev 3")?;

            // Next debug session launch config carries migrated breakpoints.
            app.press("Launch Mock Session")?;
            app.wait_for("SavedCount 1 StartedCount 1")?;
            {
                let started = dap.started.lock().unwrap();
                assert_eq!(started.len(), 1);
                assert_eq!(started[0][0].line, 4);
                assert_eq!(started[0][0].condition.as_deref(), Some("n > 0"));
                assert_eq!(started[0][1].line, 2);
            }

            // Delete target line via real keyboard input: removes breakpoint and logs notice.
            app.press("Select Target Line")?;
            app.press_key("backspace")?;
            app.wait_for("BP lines [] other [2]")?;
            app.wait_for("Decos []")?;
            app.wait_for("LastLog [dap] Removed 1 breakpoint(s) on deleted line(s) in Index.ets")?;
            app.wait_for("DapRev 4")?;

            // Undo deleted target line: restores breakpoint + condition + log expression at line 4.
            app.press_key("ctrl+z")?;
            app.wait_for("BP lines [4] other [2]")?;
            app.wait_for("Decos [3]")?;
            app.wait_for("DapRev 5")?;

            let updates = dap.updates.lock().unwrap();
            let last = updates.last().unwrap();
            assert_eq!(last.0, index_path);
            assert_eq!(last.1.len(), 1);
            assert_eq!(last.1[0].line, 4);
            assert_eq!(last.1[0].condition.as_deref(), Some("n > 0"));
            assert_eq!(last.1[0].log_message.as_deref(), Some("t={n}"));
        }
        Ok(())
    }

    #[derive(Clone)]
    struct TodoUtf16Ctx {
        root: std::path::PathBuf,
        file_path: std::path::PathBuf,
        rules: open_deveco_core::model::TodoRules,
    }

    static TODO_UTF16_CTX: std::sync::Mutex<Option<TodoUtf16Ctx>> = std::sync::Mutex::new(None);

    fn utf16_char_at(source: &str, pos: EditorPosition) -> Option<char> {
        let line = source.lines().nth(pos.line as usize)?;
        let mut units = 0u32;
        for ch in line.chars() {
            if units == pos.column {
                return Some(ch);
            }
            units += ch.len_utf16() as u32;
            if units > pos.column {
                return None;
            }
        }
        None
    }

    #[component]
    fn TodoUtf16Harness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        let ctx = TODO_UTF16_CTX.lock().unwrap().clone().unwrap();
        let todo_rules = ctx.rules.clone();
        store::seed_test_files(&[]);
        store::seed_project_context(ctx.root.clone(), "todo-utf16-demo", Vec::new());
        store::quick_preference(|p| {
            p.customization.todo = Some(todo_rules.clone());
        });
        crate::workbench::apply_keymap(open_deveco_core::KeymapSettings::default());
        crate::workbench::bind(false);
        let target_path = ctx.file_path;
        let stale_path = target_path.clone();
        let snapshot = signal(String::new());
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .child(text(move || {
                        let (line, col) = store::editor_cursor_pos();
                        format!("CursorPos {line}:{col}")
                    }))
                    .child(crate::controls::secondary_button(
                        "Inspect Editor",
                        move || {
                            let (line, col) = store::editor_cursor_pos();
                            let caret = EditorTarget::Primary
                                .api()
                                .and_then(|(_, api)| api.selections().last().map(|s| s.head))
                                .unwrap_or_default();
                            let content = store::active_content();
                            let ch = utf16_char_at(&content, caret).unwrap_or('?');
                            let ranges = todo_decorations(&target_path, &content, FontWeight::BOLD)
                                .into_iter()
                                .map(|d| {
                                    format!(
                                        "{}:{}-{}",
                                        d.range.start.line,
                                        d.range.start.column,
                                        d.range.end.column
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join(",");
                            snapshot.set(format!(
                                "Jump {line}:{col} Caret {}:{}:{ch} Decos [{ranges}]",
                                caret.line, caret.column
                            ));
                        },
                    ))
                    .child(crate::controls::secondary_button(
                        "Check Stale Mid-Surrogate Deco",
                        move || {
                            let todo_rule = open_deveco_core::model::TodoRules::default().rules[0]
                                .pattern
                                .clone();
                            store::todo::index().update(|s| {
                                s.items = std::rc::Rc::new(vec![
                                    open_deveco_core::TodoMatch {
                                        path: stale_path.clone(),
                                        line: 1,
                                        // 1-based col 5 (0-based UTF-16 unit 4) lies inside the surrogate pair of '😀'.
                                        column: 5,
                                        name: todo_rule.clone(),
                                        text: "TODO demo".into(),
                                    },
                                    open_deveco_core::TodoMatch {
                                        path: stale_path.clone(),
                                        line: 2,
                                        // Valid boundary on '🚀', but marker text starts later on the line.
                                        column: 4,
                                        name: todo_rule,
                                        text: "TODO demo".into(),
                                    },
                                ]);
                            });
                            let count = todo_decorations(
                                &stale_path,
                                &store::active_content(),
                                FontWeight::BOLD,
                            )
                            .len();
                            store::quick_preference(|p| p.customization.todo = None);
                            snapshot.set(format!("StaleDecos {count}"));
                        },
                    ))
                    .child(text(move || snapshot.get())),
            )
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .flex_row()
                    .child(
                        view()
                            .w(px(480.))
                            .h_full()
                            .child(crate::panels::todo::todo_panel()),
                    )
                    .child(view().flex_1().h_full().child(editor_pane())),
            )
    }

    #[test]
    fn todo_panel_and_editor_decorations_align_on_utf16_columns_across_themes() -> Result<(), String>
    {
        use crate::services::{app_services, set_app_services};
        use open_deveco_core::AppServices;
        use std::sync::Arc;

        struct Restore(AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
                *TODO_UTF16_CTX.lock().unwrap() = None;
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        let file_path = root.join("EmojiTodo.ets");
        let content =
            "// 😀 TODO demo\n// 🚀🔥🧪 FIXME check\n// 中文说明 TODO demo\n// TODO demo\n";
        // UTF-8 without BOM.
        std::fs::write(&file_path, content.as_bytes()).unwrap();

        let original = app_services();
        let _restore = Restore(original.clone());
        let project = Arc::new(MockMigrationProject::default());
        project.todo_files.lock().unwrap().push(file_path.clone());
        set_app_services(AppServices {
            project,
            ..original
        });
        *TODO_UTF16_CTX.lock().unwrap() = Some(TodoUtf16Ctx {
            root: root.clone(),
            file_path: file_path.clone(),
            rules: open_deveco_core::model::TodoRules::default(),
        });

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let mut config =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TodoUtf16Harness>());
            config.environment.os = nsh_core::platform::Os::Linux;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(1200.), px(780.));
            let mut app = nsh_testing::Headless::start(config).unwrap();

            for label in [
                "1:7 TODO demo",
                "2:11 FIXME check",
                "3:9 TODO demo",
                "4:4 TODO demo",
            ] {
                app.wait_for(label)?;
            }

            // Clicking + activating each hit opens/focuses the file on the exact marker start.
            for (row_label, line, col, expected_char) in [
                ("1:7 TODO demo", 1, 7, 'T'),
                ("2:11 FIXME check", 2, 11, 'F'),
                ("3:9 TODO demo", 3, 9, 'T'),
                ("4:4 TODO demo", 4, 4, 'T'),
            ] {
                app.press(row_label)?;
                app.press_key("enter")?;
                app.wait_for(&format!("CursorPos {line}:{col}"))?;
                app.press("Inspect Editor")?;
                app.wait_for(&format!(
                    "Jump {line}:{col} Caret {}:{}:{expected_char} Decos [0:6-15,1:10-21,2:8-17,3:3-12]",
                    line - 1,
                    col - 1
                ))?;
            }

            // Single-click navigation mode must also land on the first character of the marker.
            app.press("id:todo.autoscroll")?;
            app.press("2:11 FIXME check")?;
            app.wait_for("CursorPos 2:11")?;
            app.press("Inspect Editor")?;
            app.wait_for("Jump 2:11 Caret 1:10:F Decos [0:6-15,1:10-21,2:8-17,3:3-12]")?;

            // Stale or mid-surrogate columns are safely skipped instead of panicking or drifting.
            app.press("Check Stale Mid-Surrogate Deco")?;
            app.wait_for("StaleDecos 0")?;
        }

        Ok(())
    }

    #[test]
    fn multi_marker_lines_filter_decorate_and_jump_across_themes() -> Result<(), String> {
        use crate::services::{app_services, set_app_services};
        use open_deveco_core::{
            AppServices,
            model::{TodoRule, TodoRules},
        };
        use std::sync::Arc;

        struct Restore(AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
                *TODO_UTF16_CTX.lock().unwrap() = None;
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        let file_path = root.join("Markers.ets");
        let content = "// 😀 FIXME first; TODO second\n// 🚀 TODO alpha; TODO beta\n";
        std::fs::write(&file_path, content.as_bytes()).unwrap();

        let original = app_services();
        let _restore = Restore(original.clone());
        let project = Arc::new(MockMigrationProject::default());
        project.todo_files.lock().unwrap().push(file_path.clone());
        set_app_services(AppServices {
            project,
            ..original
        });
        let rules = TodoRules {
            multiline: false,
            rules: [r"\btodo\b", r"\bfixme\b"]
                .into_iter()
                .map(|pattern| TodoRule {
                    pattern: pattern.into(),
                    ..Default::default()
                })
                .collect(),
            filters: Vec::new(),
        };
        *TODO_UTF16_CTX.lock().unwrap() = Some(TodoUtf16Ctx {
            root,
            file_path,
            rules,
        });

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let mut config =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TodoUtf16Harness>());
            config.environment.os = nsh_core::platform::Os::Linux;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(1200.), px(780.));
            let mut app = nsh_testing::Headless::start(config).unwrap();

            for label in [
                "1:7 FIXME first;",
                "1:20 TODO second",
                "2:7 TODO alpha;",
                "2:19 TODO beta",
            ] {
                app.wait_for(label)?;
            }

            // Filtering by FIXME surfaces only the line-start FIXME and excludes TODO rows.
            app.type_text("id:todo.filter", "fixme")?;
            app.wait_for("Found 1 TODO item in 1 file")?;
            app.wait_for("1:7 FIXME first;")?;
            assert_eq!(app.screen().count("1:20 TODO second")?, 0);
            assert_eq!(app.screen().count("2:7 TODO alpha;")?, 0);

            app.press("1:7 FIXME first;")?;
            app.press_key("enter")?;
            app.wait_for("CursorPos 1:7")?;
            app.press("Inspect Editor")?;
            app.wait_for("Jump 1:7 Caret 0:6:F Decos [0:6-18,0:19-30,1:6-17,1:18-27]")?;

            // Filtering by TODO surfaces all 3 TODO hits (including second-on-line and repeated)
            // and excludes the leading FIXME hit.
            app.clear("id:todo.filter")?;
            app.type_text("id:todo.filter", "todo")?;
            app.wait_for("Found 3 TODO items in 1 file")?;
            assert_eq!(app.screen().count("1:7 FIXME first;")?, 0);

            for (row_label, line, col, expected_char) in [
                ("1:20 TODO second", 1, 20, 'T'),
                ("2:7 TODO alpha;", 2, 7, 'T'),
                ("2:19 TODO beta", 2, 19, 'T'),
            ] {
                app.wait_for(row_label)?;
                app.press(row_label)?;
                app.press_key("enter")?;
                app.wait_for(&format!("CursorPos {line}:{col}"))?;
                app.press("Inspect Editor")?;
                app.wait_for(&format!(
                    "Jump {line}:{col} Caret {}:{}:{expected_char} Decos [0:6-18,0:19-30,1:6-17,1:18-27]",
                    line - 1,
                    col - 1
                ))?;
            }

            // Clearing filter restores all 4 markers in left-to-right column order.
            app.clear("id:todo.filter")?;
            app.wait_for("Found 4 TODO items in 1 file")?;
            for label in [
                "1:7 FIXME first;",
                "1:20 TODO second",
                "2:7 TODO alpha;",
                "2:19 TODO beta",
            ] {
                app.wait_for(label)?;
            }
        }

        Ok(())
    }

    #[derive(Clone)]
    struct DiskUiCtx {
        root: std::path::PathBuf,
        a_path: std::path::PathBuf,
    }

    static DISK_UI_CTX: std::sync::Mutex<Option<DiskUiCtx>> = std::sync::Mutex::new(None);

    #[derive(Default)]
    struct DiskRecordingLsp {
        changes: std::sync::Mutex<Vec<(std::path::PathBuf, String)>>,
        saves: std::sync::Mutex<Vec<(std::path::PathBuf, String)>>,
    }

    impl open_deveco_core::LspService for DiskRecordingLsp {
        fn name(&self) -> &'static str {
            "disk-recording-lsp"
        }

        fn open_document(
            &self,
            _path: &std::path::Path,
            _language: open_deveco_core::LanguageId,
            _content: &str,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }

        fn change_document(
            &self,
            path: &std::path::Path,
            _language: open_deveco_core::LanguageId,
            content: &str,
        ) -> open_deveco_core::CoreResult<()> {
            self.changes
                .lock()
                .unwrap()
                .push((path.to_path_buf(), content.to_owned()));
            Ok(())
        }

        fn did_save(
            &self,
            path: &std::path::Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<()> {
            self.saves
                .lock()
                .unwrap()
                .push((path.to_path_buf(), content.to_owned()));
            Ok(())
        }

        fn lint_document(
            &self,
            _path: &std::path::Path,
            _content: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::Diagnostic>> {
            Ok(Vec::new())
        }

        fn format_document(
            &self,
            _path: &std::path::Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<String> {
            Ok(content.to_owned())
        }
    }

    #[component]
    fn DiskConflictHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        let ctx = DISK_UI_CTX.lock().unwrap().clone().unwrap();
        store::open_here(vec![ctx.root]);
        store::split_tab(0, store::SplitDirection::Right);
        store::focus_group(GroupId::PRIMARY);
        crate::workbench::apply_keymap(open_deveco_core::KeymapSettings::default());
        crate::workbench::bind(false);
        let a_edit = ctx.a_path.clone();
        let inspected = signal(String::new());

        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap_2()
                    .child(crate::controls::secondary_button("Poll Changes", || {
                        store::poll_workspace_fs_changes();
                    }))
                    .child(crate::controls::secondary_button("Refresh Tree", || {
                        store::refresh_workspace_tree();
                    }))
                    .child(crate::controls::secondary_button("Open B", || {
                        store::select_file(1);
                    }))
                    .child(crate::controls::secondary_button("Open A", || {
                        store::select_file(0);
                    }))
                    .child(crate::controls::secondary_button("Edit A Local", {
                        let a_edit = a_edit.clone();
                        move || {
                            let idx = store::search_file_index(&a_edit).unwrap();
                            store::update_file_content(idx, "local-edit\nline2".into());
                        }
                    }))
                    .child(crate::controls::secondary_button(
                        "Edit A Kept",
                        move || {
                            let idx = store::search_file_index(&a_edit).unwrap();
                            store::update_file_content(idx, "kept-local\nfinal".into());
                        },
                    ))
                    .child(crate::controls::secondary_button("Close Compare", || {
                        crate::editor::compare::close_active(store::split_focused());
                    }))
                    .child(crate::controls::secondary_button(
                        "Inspect Panes",
                        move || {
                            let ep = EditorTarget::Primary
                                .api()
                                .map(|(_, api)| api.value().replace('\n', "|"))
                                .unwrap_or_default();
                            let es = EditorTarget::from_group(GroupId::SPLIT)
                                .api()
                                .map(|(_, api)| api.value().replace('\n', "|"))
                                .unwrap_or_default();
                            inspected.set(format!("EP=[{ep}] ES=[{es}]"));
                        },
                    )),
            )
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap_3()
                    .child(text(move || inspected.get()))
                    .child(text(|| {
                        let p = store::pane_content(GroupId::PRIMARY).replace('\n', "|");
                        let s = store::pane_content(GroupId::SPLIT).replace('\n', "|");
                        let dirty = store::is_tab_dirty(0);
                        let modal = crate::modals::is_open();
                        format!("P=[{p}] S=[{s}] dirty={dirty} modal={modal}")
                    })),
            )
            .child(view().flex_1().w_full().min_h(px(0.)).child(editor_pane()))
    }

    #[test]
    fn external_disk_changes_reload_clean_splits_and_resolve_save_conflicts_across_themes()
    -> Result<(), String> {
        use crate::services::{app_services, set_app_services};
        use open_deveco_core::{AppServices, ProjectTreeItem};
        use std::sync::Arc;

        struct Restore(AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
                *DISK_UI_CTX.lock().unwrap() = None;
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        let a_path = root.join("A.ets");
        let b_path = root.join("B.ets");
        let original = app_services();
        let _restore = Restore(original.clone());
        let project = Arc::new(MockMigrationProject::default());
        *project.workspace_files.lock().unwrap() = vec![
            ProjectTreeItem {
                relative_path: "A.ets".into(),
                name: "A.ets".into(),
                parent_relative_path: None,
                depth: 0,
                is_dir: false,
                language: None,
                directory_role: None,
                module_kind: None,
                modified_ms: None,
            },
            ProjectTreeItem {
                relative_path: "B.ets".into(),
                name: "B.ets".into(),
                parent_relative_path: None,
                depth: 0,
                is_dir: false,
                language: None,
                directory_role: None,
                module_kind: None,
                modified_ms: None,
            },
        ];
        let lsp = Arc::new(DiskRecordingLsp::default());
        set_app_services(AppServices {
            project: project.clone(),
            lsp: lsp.clone(),
            ..original
        });
        *DISK_UI_CTX.lock().unwrap() = Some(DiskUiCtx {
            root: root.clone(),
            a_path: a_path.clone(),
        });

        let timeout = Duration::from_secs(2);
        let mut light_dialog_bg = None;
        let mut dark_dialog_bg = None;
        let mut light_banner_bg = None;
        let mut dark_banner_bg = None;

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            std::fs::write(&a_path, "v1\nline2").unwrap();
            std::fs::write(&b_path, "b1").unwrap();
            project.workspace_changes.lock().unwrap().take();
            lsp.changes.lock().unwrap().clear();
            lsp.saves.lock().unwrap().clear();

            let mut config =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<DiskConflictHarness>());
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(1280.), px(780.));
            let mut app = nsh_testing::Headless::start(config).unwrap();

            app.wait_for("P=[v1|line2] S=[v1|line2] dirty=false modal=false")?;
            app.wait_for("id:workspace-editor")?;
            app.wait_for("id:split-editor")?;

            // 1. Watcher / tree refresh updates both primary & split panes and LSP for clean tabs.
            std::fs::write(&a_path, "v2\nchanged").unwrap();
            *project.workspace_changes.lock().unwrap() = Some(vec![a_path.clone()]);
            app.press("Poll Changes")?;
            app.wait_for("P=[v2|changed] S=[v2|changed] dirty=false modal=false")?;
            app.press("Inspect Panes")?;
            app.wait_for("EP=[v2|changed] ES=[v2|changed]")?;
            assert!(
                lsp.changes
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|(p, c)| p == &a_path && c == "v2\nchanged")
            );

            // 2. Reactivating a clean already-open tab checks disk too.
            app.press("Open B")?;
            std::fs::write(&a_path, "v3\nreactivated").unwrap();
            app.press("Open A")?;
            app.wait_for("P=[v3|reactivated] S=[v3|reactivated] dirty=false modal=false")?;
            assert!(
                lsp.changes
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|(p, c)| p == &a_path && c == "v3\nreactivated")
            );

            // 3. External edit BEFORE refresh + local edit + Save blocks overwrite and pops conflict modal.
            std::fs::write(&a_path, "v4\ndisk-before-refresh").unwrap();
            app.press("Edit A Local")?;
            app.wait_for("P=[local-edit|line2] S=[local-edit|line2] dirty=true modal=false")?;
            app.press_key("mod+s")?;
            app.wait_for("id:disk-conflict-dialog")?;
            app.wait_for("P=[local-edit|line2] S=[local-edit|line2] dirty=true modal=true")?;
            assert_eq!(
                std::fs::read_to_string(&a_path).unwrap(),
                "v4\ndisk-before-refresh"
            );
            assert!(lsp.saves.lock().unwrap().is_empty());

            let dialog_bg = app
                .screen()
                .view_style("id:disk-conflict-dialog")?
                .and_then(|s| s.background_color);
            assert!(dialog_bg.is_some());
            if scheme == nsh_core::platform::ColorScheme::Light {
                light_dialog_bg = dialog_bg;
            } else {
                dark_dialog_bg = dialog_bg;
            }

            // 4. Escape cancels dialog cleanly without clobbering disk or memory; banner shows in both panes.
            app.press_key("escape")?;
            app.wait_for_gone("id:disk-conflict-dialog", timeout)?;
            app.wait_for("id:editor-banners >> id:editor-banner.disk-conflict")?;
            app.wait_for("id:editor-banners.split >> id:editor-banner.disk-conflict")?;
            let banner_bg = app
                .screen()
                .view_style("id:editor-banners >> id:editor-banner.disk-conflict")?
                .and_then(|s| s.background_color);
            assert!(banner_bg.is_some());
            if scheme == nsh_core::platform::ColorScheme::Light {
                light_banner_bg = banner_bg;
            } else {
                dark_banner_bg = banner_bg;
            }

            // Keyboard Tab cycles compare -> reload -> cancel -> keep_memory (Tab x2 lands on Cancel).
            app.press_key("mod+s")?;
            app.wait_for("id:conflict-compare")?;
            app.press_key("tab")?;
            app.press_key("tab")?;
            app.press_key("return")?;
            app.wait_for_gone("id:disk-conflict-dialog", timeout)?;

            // 5. Conflict modal Compare opens Memory vs Disk diff and preserves both versions until resolved.
            app.press_key("mod+s")?;
            app.wait_for("id:conflict-compare")?;
            app.press("id:conflict-compare")?;
            app.wait_for_gone("id:disk-conflict-dialog", timeout)?;
            app.wait_for("id:compare-editor-left")?;
            app.wait_for("id:compare-editor-right")?;
            app.press("Close Compare")?;
            app.wait_for_gone("id:compare-editor-left", timeout)?;

            // 6. Reload action from banner discards conflict, updates both split panes and LSP.
            app.press("id:editor-banners >> id:editor-banner.disk-conflict.reload")?;
            app.wait_for_gone("id:editor-banner.disk-conflict", timeout)?;
            app.wait_for(
                "P=[v4|disk-before-refresh] S=[v4|disk-before-refresh] dirty=false modal=false",
            )?;
            app.press("Inspect Panes")?;
            app.wait_for("EP=[v4|disk-before-refresh] ES=[v4|disk-before-refresh]")?;

            // 7. Keep Memory Changes explicitly writes memory over disk and clears conflict cleanly.
            app.press("Edit A Kept")?;
            std::fs::write(&a_path, "v5\nother").unwrap();
            app.press_key("mod+s")?;
            app.wait_for("id:conflict-overwrite")?;
            app.press("id:conflict-overwrite")?;
            app.wait_for_gone("id:disk-conflict-dialog", timeout)?;
            app.wait_for("P=[kept-local|final] S=[kept-local|final] dirty=false modal=false")?;
            assert_eq!(
                std::fs::read_to_string(&a_path).unwrap(),
                "kept-local\nfinal"
            );
            assert!(
                lsp.saves
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|(p, c)| p == &a_path && c == "kept-local\nfinal")
            );
        }

        assert_ne!(light_dialog_bg, dark_dialog_bg);
        assert_ne!(light_banner_bg, dark_banner_bg);
        Ok(())
    }
}
