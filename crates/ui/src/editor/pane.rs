//! 多标签主/分屏代码编辑器及 LSP 诊断、补全、Hover 与断点装饰适配。

use std::time::Duration;

use nsh_base::editor::{
    EditorApi, EditorCodeActionRequest, EditorCompletionItem, EditorCompletionKind,
    EditorCompletionRequest, EditorContextMenuEvent, EditorDecoration, EditorDefinitionRequest,
    EditorDefinitionTrigger, EditorDiagnostic, EditorDiagnosticSeverity, EditorFoldRange,
    EditorGutterMark, EditorGutterPlacement, EditorHoverEvent, EditorOverviewRulerLane,
    EditorOverviewRulerMark, EditorPosition, EditorRange, EditorSelection,
};
use nsh_base::{editor, resizable_panel, resizable_panel_group, theme};
use nsh_core::LineHeight;
use nsh_core::geometry::Axis;
use nsh_core::prelude::*;
use open_deveco_core::{CompletionKind, DiagnosticSeverity, MediaKind, TextPosition, TextRange};

use crate::controls::lucide_icon;
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::plugins::{self, EditorTarget};
use crate::store::{self, SplitDirection, breadcrumbs::Position};

pub fn editor_pane() -> impl IntoElement {
    use plugins::vcs::diff_tabs;
    // Switching buffers can reuse the editor without firing its hover-end event.
    let active = computed(store::active_file_index);
    store::watch_companion();
    let split_mode = computed(store::split_mode);
    let was_split = std::cell::Cell::new(false);
    effect(move || {
        let split = split_mode.get().is_some();
        if was_split.replace(split) && !split {
            untracked(|| {
                diff_tabs::close_group(true);
                store::focus_group(false);
                nsh_core::element::after_render(|| EditorTarget::Primary.focus_source());
            });
        }
    });
    let occupied = computed(|| store::active_file_index().is_some() || diff_tabs::has_tabs(false));
    effect(move || {
        let _ = active.get();
        store::clear_hover_tooltip();
    });
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(when(
            move || occupied.get(),
            || {
                let extent = signal((0_f32, 0_f32));
                view()
                    .flex_1()
                    .w_full()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .on_layout(move |b: &Bounds<Points>| {
                        extent.set((b.size.width.0, b.size.height.0))
                    })
                    .child(
                        resizable_panel_group()
                            .on_resize(|sizes: &Vec<Points>| {
                                if let [a, b] = sizes.as_slice()
                                    && a.0 > 0.
                                    && b.0 > 0.
                                {
                                    store::session::set_split_ratio(a.0 / (a.0 + b.0));
                                }
                            })
                            .axis(move || {
                                if store::split_mode() == Some(SplitDirection::Right) {
                                    Axis::Horizontal
                                } else {
                                    Axis::Vertical
                                }
                            })
                            .handle_class(
                                "bg-border group-hover:bg-primary group-active:bg-primary",
                            )
                            .child(
                                resizable_panel()
                                    .size(move || {
                                        let direction = store::split_mode()?;
                                        let ratio = store::session::split_ratio()?;
                                        let total = if direction == SplitDirection::Right {
                                            extent.get().0
                                        } else {
                                            extent.get().1
                                        };
                                        (total > 0.).then(|| px((total - 1.) * ratio))
                                    })
                                    .min_size(px(140.0))
                                    .child(group_editor(false)),
                            )
                            .child(
                                resizable_panel()
                                    .visible(move || store::split_mode().is_some())
                                    .min_size(px(140.0))
                                    .child(split_editor_view()),
                            ),
                    )
            },
        ))
        .child(when(
            move || !occupied.get(),
            || {
                view()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(
                        text(tr("editor.no_open_file"))
                            .text_size(px(14.0))
                            .line_height(LineHeight::Normal)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        text(tr("editor.no_open_file_hint"))
                            .text_size(px(12.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
}

pub(super) fn split_editor_view() -> impl IntoElement {
    group_editor(true)
}

fn group_editor(split: bool) -> impl IntoElement {
    use plugins::vcs::diff_tabs;
    view()
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .child(super::group_tabs::tab_bar(split))
        // The editor instance owns selection, viewport and undo history.
        // A comparison covers the group temporarily without recreating it.
        .child(source_editor(split).style_when(move || diff_tabs::visible(split), |s| s.hidden()))
        .child(when(
            move || diff_tabs::visible(split),
            move || diff_tabs::content(split),
        ))
}

fn source_editor(split: bool) -> View {
    let markdown =
        move || store::pane_path(split).is_some_and(|p| super::markdown::is_markdown_path(&p));
    let mode = signal(super::markdown::PreviewMode::Split);
    let scroll = signal(0f32);
    let breadcrumbs = super::breadcrumbs::Bar::new(split);
    view()
        .flex_col()
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .child(breadcrumbs.slot(Position::Top))
        .child(
            when(
                move || {
                    store::pane_path(split).is_some_and(|path| store::analysis::is_package(&path))
                },
                move || {
                    dynamic(move || match store::pane_path(split) {
                        Some(path) => super::package::inspector(path).into_element(),
                        None => view().into_element(),
                    })
                },
            )
            .otherwise(move || {
                when(
                    move || {
                        store::pane_path(split)
                            .is_some_and(|path| MediaKind::from_path(&path).is_some())
                    },
                    move || {
                        dynamic(move || {
                            let Some(path) = store::pane_path(split) else {
                                return view().into_element();
                            };
                            if split {
                                super::media::preview::<true>(&path).into_element()
                            } else {
                                super::media::media_preview_view(&path).into_element()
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
                        .child(
                            view()
                                .flex_1()
                                .w_full()
                                .min_h(px(0.))
                                .flex_row()
                                .child(when(
                                    move || {
                                        !markdown()
                                            || mode.get() != super::markdown::PreviewMode::Preview
                                    },
                                    move || {
                                        let source = each(
                                            move || store::pane_document(split),
                                            Clone::clone,
                                            move |_, _| code_editor_pane(split, breadcrumbs.cursor),
                                        );
                                        let content = if split {
                                            source.into_element()
                                        } else {
                                            plugins::editor_workspace(super::manifest::workspace(
                                                source,
                                            ))
                                            .into_element()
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
                                        markdown()
                                            && mode.get() != super::markdown::PreviewMode::Editor
                                    },
                                    move || {
                                        view()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .h_full()
                                            .border_l_1()
                                            .border_color(|| theme().border)
                                            .child(dynamic(move || {
                                                let Some(path) = store::pane_path(split) else {
                                                    return view().into_element();
                                                };
                                                super::markdown::markdown_preview_view(
                                                    path,
                                                    std::sync::Arc::from(
                                                        store::pane_content(split).as_str(),
                                                    ),
                                                    scroll,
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
    diags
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

fn to_editor_decorations(
    breakpoints: Vec<open_deveco_core::SourceBreakpoint>,
    paused_line: Option<u32>,
) -> Vec<EditorDecoration> {
    let mut decos = Vec::new();
    for bp in breakpoints {
        let line1 = bp.line;
        let mark = if !bp.enabled {
            "bg-gray-400"
        } else if bp.log_message.is_some() {
            "bg-green-500"
        } else if bp.condition.is_some() || bp.hit_condition.is_some() {
            "bg-orange-500"
        } else {
            "bg-red-500"
        };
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

fn hint_labels(split: bool) -> impl Iterator<Item = EditorDecoration> {
    store::inlay_hints(split).into_iter().map(|h| {
        let pos = EditorPosition::new(h.position.line, h.position.column);
        let mut d = EditorDecoration::default();
        d.range = EditorRange::new(pos, pos);
        d.label = Some(h.label.into());
        d.label_class = Some("bg-muted text-muted-foreground rounded-sm px-1 text-xs".into());
        d
    })
}

fn inline_debug_labels(split: bool) -> Vec<EditorDecoration> {
    store::active_inline_debug_values(split)
        .into_iter()
        .map(|entry| {
            let pos = EditorPosition::new(entry.line0, entry.col_utf16);
            let mut d = EditorDecoration::default();
            d.range = EditorRange::new(pos, pos);
            d.label = Some(format!("  // {}", entry.label).into());
            d.label_class = Some(
                "text-amber-600 dark:text-amber-400/90 italic text-xs pl-2 select-none".into(),
            );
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

fn condition_popover(slot: Signal<Option<ConditionDraft>>) -> impl IntoElement {
    use crate::controls::{primary_button, secondary_button, text_field};
    overlay()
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
            let point = draft.point.clone();
            let save = move || {
                let hit_raw = hits.get_untracked();
                let hit_trimmed = hit_raw.trim();
                if !hit_trimmed.is_empty() && !hit_trimmed.parse::<u64>().is_ok_and(|n| n > 0) {
                    return;
                }
                let mut updated = point.clone();
                let c = cond.get_untracked();
                updated.condition = (!c.trim().is_empty()).then(|| c.trim().to_owned());
                updated.hit_condition = (!hit_trimmed.is_empty()).then(|| hit_trimmed.to_owned());
                let l = log.get_untracked();
                updated.log_message = (!l.trim().is_empty()).then(|| l.trim().to_owned());
                store::update_single_breakpoint(updated);
                slot.set(None);
            };
            let submit = save.clone();
            let file_label = draft
                .point
                .file
                .file_name()
                .map(|n| format!("{}:{}", n.to_string_lossy(), draft.point.line))
                .unwrap_or_else(|| format!(":{}", draft.point.line));
            view()
                .test_id("breakpoint-condition-popover")
                .w(px(300.))
                .p_2p5()
                .flex_col()
                .gap_2()
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .on_key_down(move |e: &nsh_core::KeyEvent| {
                    if e.key.as_ref() == "Escape" {
                        slot.set(None);
                    }
                })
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
                                .on_press(move || slot.set(None))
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
                .child(
                    text_field()
                        .w_full()
                        .auto_focus(true)
                        .test_id("bp-popover-condition")
                        .placeholder(tr_string("debugger.condition"))
                        .value(move || cond.get())
                        .on_change(move |v: &str| cond.set(v.to_owned()))
                        .on_submit(move |_: &str| submit()),
                )
                .child(
                    text_field()
                        .w_full()
                        .test_id("bp-popover-hits")
                        .placeholder(tr_string("debugger.hits"))
                        .value(move || hits.get())
                        .on_change(move |v: &str| hits.set(v.to_owned())),
                )
                .child(
                    text_field()
                        .w_full()
                        .test_id("bp-popover-log")
                        .placeholder(tr_string("debugger.log"))
                        .value(move || log.get())
                        .on_change(move |v: &str| log.set(v.to_owned())),
                )
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .gap_1p5()
                        .child(secondary_button(tr("debugger.cancel"), move || {
                            slot.set(None)
                        }))
                        .child(primary_button(tr("debugger.done"), save).disabled(move || {
                            let raw = hits.get();
                            let t = raw.trim();
                            !t.is_empty() && !t.parse::<u64>().is_ok_and(|n| n > 0)
                        })),
                )
                .into_element()
        }))
}

pub(crate) fn font_features(on: bool) -> nsh_core::FontFeatureSettings {
    nsh_core::FontFeatureSettings::new(&[(*b"liga", on as u32), (*b"calt", on as u32)])
        .expect("valid OpenType features")
}

fn code_editor_pane(split: bool, cursor: Signal<TextPosition>) -> impl IntoElement {
    cursor.set(TextPosition::default());
    let target = if split {
        EditorTarget::Split
    } else {
        EditorTarget::Primary
    };
    let active = move || store::split_focused() == split;
    let companion = move || !active();
    let editor_ref = target.mount();
    let source = computed(move || store::pane_content(split));
    let path = computed(move || store::pane_path(split));
    let suggestions = computed(move || store::ai::edit::blocks(split, source, path));
    let focused = super::find::source_focus(target);
    reveal_on_keyboard(target, focused);
    effect(move || {
        if !focused.get() {
            return;
        }
        for (key, redo) in [("mod+z", false), ("mod+shift+z", true), ("mod+y", true)] {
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
    let syntax_viewport = signal((0, 127));
    let syntax = target.syntax(display, syntax_viewport);
    let coverage = store::coverage_decorations(split);
    let hypium = store::testing::decorations(split);
    let debug_marks = computed(move || {
        (
            store::pane_points(split),
            store::pane_debug_paused_line(split),
        )
    });
    let jump_ref = editor_ref;
    let _jump_poll = set_interval(Duration::from_millis(60), move || {
        if active()
            && let Some((line, col)) = store::take_pending_jump()
        {
            // A source location must never transfer focus to a hidden buffer.
            plugins::show_source();
            store::set_editor_cursor(line, col);
            store::set_editor_cursor_pos(line.saturating_add(1), col.saturating_add(1));
            if let Some(api) = jump_ref.api::<EditorApi>() {
                api.focus();
                api.scroll_to_line(line);
                api.set_selections(vec![EditorSelection::caret(EditorPosition::new(line, col))]);
            }
        }
    });
    let comp_ref = editor_ref;
    let def_ref = editor_ref;
    let cond_popover = signal(None::<ConditionDraft>);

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
                    if let Some(bp) = bp {
                        let bp_for_cond = bp.clone();
                        let bp_enabled = bp.enabled;
                        let pos = ev.page_position;
                        items.push(FloatingMenuItem::action(
                            Some(Lucide::Pencil),
                            nsh_core::t!("debugger.edit_condition"),
                            None,
                            false,
                            move || {
                                cond_popover.set(Some(ConditionDraft {
                                    point: bp_for_cond.clone(),
                                    x: pos.x.0,
                                    y: pos.y.0,
                                }));
                            },
                        ));
                        items.push(FloatingMenuItem::action(
                            Some(if bp_enabled {
                                Lucide::CircleOff
                            } else {
                                Lucide::CircleDot
                            }),
                            nsh_core::t!("debugger.toggle"),
                            None,
                            false,
                            move || store::toggle_breakpoint_enabled_at_line(line),
                        ));
                        items.push(FloatingMenuItem::action(
                            Some(Lucide::SlidersHorizontal),
                            nsh_core::t!("debugger.view"),
                            None,
                            false,
                            move || crate::windows::breakpoints::edit(bp.clone()),
                        ));
                    }
                    show_floating_context_menu(ev.page_position, items);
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
        .child(
            view()
                .relative()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .pl(px(super::gutter::WIDTH))
                .on_wheel(move |event: &nsh_core::WheelEvent| {
                    let delta = event.delta.points(px(32.)).y.0;
                    if (event.modifiers.ctrl || event.modifiers.cmd) && delta != 0. {
                        store::zoom_pane(split, if delta < 0. { 1 } else { -1 });
                    }
                })
                .child(
                    editor()
                        .auto_focus(active() && store::focus_binding())
                        .test_id(if split {
                            "split-editor"
                        } else {
                            "workspace-editor"
                        })
                        .classes(crate::theme::editor_classes())
                        .styles(super::gutter::styles())
                        .bg(|| crate::theme::role("editor-background"))
                        .text_color(|| crate::theme::role("editor-foreground"))
                        .font_family(|| {
                            store::editor_pref(|p| {
                                (!p.editor_font.is_empty())
                                    .then(|| SharedString::from(p.editor_font.clone()))
                            })
                        })
                        .font_size(move || px(store::pane_font_size(split)))
                        .line_height(move || {
                            px(store::pane_font_size(split)
                                * store::editor_pref(|p| f32::from(p.line_height_percent))
                                / 100.)
                        })
                        .tab_size(move || Some(store::format::indent(companion()).0))
                        .hard_tabs(move || Some(!store::format::indent(companion()).1))
                        .read_only(move || store::format::locked(companion()))
                        .soft_wrap(move || store::pane_wrap(split))
                        .component_ref(&editor_ref)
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
                        .language(move || Some(store::pane_language(split)))
                        .diagnostics(move || to_editor_diagnostics(store::pane_diagnostics(split)))
                        .decorations(move || {
                            let (breakpoints, paused_line) = debug_marks.get();
                            let mut decorations = coverage.get();
                            decorations.extend(hypium.get());
                            decorations.extend(to_editor_decorations(breakpoints, paused_line));
                            decorations.extend(syntax.get());
                            if active() {
                                decorations.extend(plugins::annotations::decorations());
                            }
                            decorations.extend(super::navigation::marks(split));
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
                            decorations.extend(store::git::decorations(split));
                            decorations.extend(hint_labels(split));
                            decorations.extend(inline_debug_labels(split));
                            decorations.extend(store::vision::decorations(split));
                            decorations
                        })
                        .blocks(move || {
                            let mut blocks = if active() {
                                plugins::annotations::blocks()
                            } else {
                                Vec::new()
                            };
                            blocks.extend(suggestions.get());
                            blocks.extend(store::vision::blocks(split));
                            blocks.extend(crate::panels::testing::lenses(split));
                            blocks
                        })
                        .render_block(move |block| {
                            if block.id.starts_with("ai:") {
                                store::ai::edit::render(block)
                            } else if block.id.starts_with("vision:") {
                                store::vision::render(split, block)
                            } else if block.id.starts_with("hypium:") {
                                crate::panels::testing::render_lens(block)
                            } else {
                                plugins::annotations::render(block)
                            }
                        })
                        .fold_ranges(move || {
                            Some(
                                store::pane_folds(split)
                                    .into_iter()
                                    .map(|range| {
                                        EditorFoldRange::new(range.start_line, range.end_line)
                                    })
                                    .collect(),
                            )
                        })
                        .completion(true)
                        .inline_completion_delay(750.)
                        .on_inline_completion_request(store::ai::inline)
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
                            focused.set(true);
                            target.focused();
                            if let Some(pos) = editor_ref
                                .api::<EditorApi>()
                                .and_then(|api| api.selections().last().map(|s| s.head))
                            {
                                cursor.set(TextPosition {
                                    line: pos.line,
                                    column: pos.column,
                                });
                                store::set_editor_cursor(pos.line, pos.column);
                                store::set_editor_cursor_pos(pos.line + 1, pos.column + 1);
                            }
                        })
                        .on_blur(move || focused.set(false))
                        .on_context_menu(move |event: &EditorContextMenuEvent| {
                            plugins::editor_menu(target, event);
                        })
                        .on_change(move |next: &SharedString| {
                            if !active() {
                                return;
                            }
                            target.changed(None);
                            store::update_active_content(store::vision::edit(split, next));
                        })
                        .on_selection_change(move |selections: &Vec<EditorSelection>| {
                            target.changed(Some(selections));
                            if let Some(primary) = selections.last() {
                                cursor.set(TextPosition {
                                    line: primary.head.line,
                                    column: primary.head.column,
                                });
                                if !active() {
                                    return;
                                }
                                store::vision::moved(split, primary.head);
                                store::set_editor_cursor(primary.head.line, primary.head.column);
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
                            let id = req.id;
                            store::request_completions_async(
                                req.position.line,
                                req.position.column,
                                move |results| {
                                    let items = results
                                        .into_iter()
                                        .map(|item| {
                                            let mut ed_item = EditorCompletionItem::new(item.label);
                                            ed_item.kind =
                                                Some(to_editor_completion_kind(item.kind));
                                            ed_item.detail = item.detail.map(Into::into);
                                            ed_item.documentation =
                                                item.documentation.map(Into::into);
                                            ed_item.insert_text = item.insert_text.map(Into::into);
                                            ed_item.filter_text = item.filter_text.map(Into::into);
                                            ed_item.sort_text = item.sort_text.map(Into::into);
                                            ed_item.range = item.range.map(|range| {
                                                EditorRange::new(
                                                    EditorPosition::new(
                                                        range.start.line,
                                                        range.start.column,
                                                    ),
                                                    EditorPosition::new(
                                                        range.end.line,
                                                        range.end.column,
                                                    ),
                                                )
                                            });
                                            ed_item
                                        })
                                        .collect();
                                    if let Some(api) = comp_ref.api::<EditorApi>() {
                                        api.present_completions(id, items, Some(false));
                                    }
                                },
                            );
                        })
                        .on_definition_request(move |req: &EditorDefinitionRequest| {
                            let hover = req.trigger == EditorDefinitionTrigger::Hover;
                            let (id, range) = (req.id, req.range);
                            if !hover {
                                target.focused();
                            }
                            store::pane_definition(
                                split,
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
                                split,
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
                    split,
                    editor_ref,
                    focused,
                    syntax_viewport,
                )),
        )
        .child(when(
            move || cond_popover.with(|c| c.is_some()),
            move || condition_popover(cond_popover),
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
            nsh_core::element::after_render(move || {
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
mod debug_gutter_tests {
    use super::*;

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
}
