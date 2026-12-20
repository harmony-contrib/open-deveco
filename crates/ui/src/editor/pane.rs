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

use crate::controls::{hint_tooltip, lucide_icon, with_context_menu};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::plugins::{self, EditorTarget, Target};
use crate::store::{self, SplitDirection};

use super::tab_menu::tab_context_menu_items;

fn unsaved_indicator() -> impl IntoElement {
    view()
        .test_id("tab-unsaved")
        .accessible(true)
        .label(tr("editor.unsaved"))
        .tooltip(hint_tooltip(tr("editor.unsaved")))
        .child(
            view()
                .w(px(7.))
                .h(px(7.))
                .rounded_full()
                .bg(|| theme().ring),
        )
}

pub fn editor_pane() -> impl IntoElement {
    // Switching buffers can reuse the editor without firing its hover-end event.
    let active = computed(store::active_file_index);
    let package = computed(store::analysis::active_package);
    effect(move || {
        let _ = active.get();
        store::clear_hover_tooltip();
    });
    let tab_bar = scroll().horizontal().flex_1().min_w(px(0.0)).child(
        view().flex_row().items_center().child(each(
            store::open_tabs,
            |idx| *idx,
            |item, _| {
                let idx = item.get_untracked();
                let active = computed(move || store::active_file_index() == Some(idx));
                let selected = move || active.get();
                let hovered = signal(false);
                let anchor = element_ref();
                effect(move || {
                    if selected() {
                        anchor.reveal(Default::default());
                    }
                });
                let file_icon = plugins::file_icon(
                    move || store::tab_label(idx),
                    store::tab_language(idx),
                    None,
                );
                let tab_item = view()
                    .element_ref(&anchor)
                    .on_mouse_enter(move |_: &nsh_core::MouseEvent| hovered.set(true))
                    .on_mouse_leave(move |_: &nsh_core::MouseEvent| hovered.set(false))
                    .on_mouse_up(move |e: &nsh_core::MouseEvent| {
                        if e.button == Some(nsh_core::MouseButton::Middle) {
                            store::close_tab(idx);
                        }
                    })
                    .relative()
                    .h(px(40.0))
                    .flex_row()
                    .items_center()
                    .pr_1p5()
                    .bg(move || {
                        if selected() {
                            theme().background
                        } else {
                            theme().sidebar
                        }
                    })
                    .hover(|s| {
                        s.bg(move || {
                            if selected() {
                                theme().background
                            } else {
                                theme().accent
                            }
                        })
                    })
                    .child(
                        nsh_base::button()
                            .test_id(&format!("editor-tab-{idx}"))
                            .selected(selected)
                            .tooltip(hint_tooltip(move || store::tab_path(idx)))
                            .on_press(move || super::activate_file(idx))
                            .h_full()
                            .flex_row()
                            .gap_1p5()
                            .pl_2p5()
                            .pr_1p5()
                            .child(when(
                                move || store::is_tab_pinned(idx),
                                || lucide_icon(Lucide::Pin, 11.0, move || color(theme().ring)),
                            ))
                            .child(file_icon)
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
                            })
                            .items_center()
                            .justify_center()
                            .child(
                                text(move || store::tab_label(idx))
                                    .max_w(px(200.))
                                    .truncate()
                                    .text_size(px(13.5))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || {
                                        if selected() {
                                            theme().foreground
                                        } else {
                                            theme().muted_foreground
                                        }
                                    }),
                            ),
                    )
                    .child(when(move || store::is_tab_dirty(idx), unsaved_indicator))
                    .child(
                        nsh_base::button()
                            .test_id(&format!("close-tab-{idx}"))
                            .accessibility_label(tr("editor.close_tab"))
                            .tooltip(crate::controls::hint_tooltip_with_shortcut(
                                "editor.close_tab",
                            ))
                            .style_when(move || !selected() && !hovered.get(), |s| s.opacity(0.))
                            .on_press(move || store::close_tab(idx))
                            .w(px(18.0))
                            .h(px(18.0))
                            .focus_visible(|s| {
                                s.opacity(1.)
                                    .outline(px(2.0))
                                    .outline_color(move || theme().ring)
                            })
                            .items_center()
                            .justify_center()
                            .rounded(px(3.0))
                            .hover(|s| s.bg(move || theme().secondary))
                            .child(lucide_icon(Lucide::X, 12.0, move || {
                                color(theme().muted_foreground)
                            })),
                    )
                    .child(when(selected, || {
                        view()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .h(px(3.0))
                            .bg(move || theme().ring)
                    }));

                let mut items = tab_context_menu_items(idx);
                items.push(plugins::menu_items("editorTab.context", Target::Tab(idx)));
                with_context_menu(tab_item, items)
            },
        )),
    );

    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            view()
                .h(px(40.0))
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .justify_between()
                .bg(move || theme().sidebar)
                .border_b_1()
                .border_color(move || theme().border)
                .child(tab_bar)
                .child(when(
                    || store::open_tabs().len() > 1,
                    || {
                        crate::controls::icon_menu(
                            Lucide::ChevronDown,
                            "interaction.open_tabs",
                            24.,
                        )
                        .child(dynamic(|| {
                            store::navigation::recent_tabs()
                                .into_iter()
                                .map(|idx| {
                                    crate::controls::context_menu_action(
                                        (Some(idx) == store::active_file_index())
                                            .then_some(Lucide::Check),
                                        store::tab_label(idx),
                                        None,
                                        || false,
                                        move || super::activate_file(idx),
                                    )
                                    .into_element()
                                })
                                .collect::<Vec<_>>()
                        }))
                    },
                ))
                .child(when(
                    move || store::active_file_index().is_some(),
                    || {
                        view()
                            .px_1p5()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(crate::controls::command_button(
                                Lucide::Columns2,
                                "editor.split_right",
                                || store::split_mode() == Some(SplitDirection::Right),
                                || {
                                    if let Some(idx) = store::active_file_index() {
                                        store::split_tab(idx, SplitDirection::Right);
                                    }
                                },
                            ))
                            .child(crate::controls::command_button(
                                Lucide::Rows2,
                                "editor.split_down",
                                || store::split_mode() == Some(SplitDirection::Down),
                                || {
                                    if let Some(idx) = store::active_file_index() {
                                        store::split_tab(idx, SplitDirection::Down);
                                    }
                                },
                            ))
                    },
                )),
        )
        .child(when(
            move || package.get().is_some(),
            move || {
                dynamic(move || match package.get() {
                    Some(path) => super::package::inspector(path).into_element(),
                    None => view().into_element(),
                })
            },
        ))
        .child(when(
            move || store::active_file_index().is_some() && package.get().is_none(),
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
                                    store::session::resized(|s| s.split = Some(a.0 / (a.0 + b.0)));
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
                                        let ratio = store::session::sizes().split?;
                                        let total = if direction == SplitDirection::Right {
                                            extent.get().0
                                        } else {
                                            extent.get().1
                                        };
                                        (total > 0.).then(|| px((total - 1.) * ratio))
                                    })
                                    .min_size(px(140.0))
                                    .child(
                                        when(
                                            || {
                                                store::active_file_path().is_some_and(|p| {
                                                    MediaKind::from_path(&p).is_some()
                                                })
                                            },
                                            || {
                                                dynamic(move || {
                                                    let Some(path) = store::active_file_path()
                                                    else {
                                                        return view().into_element();
                                                    };
                                                    if MediaKind::from_path(&path).is_none() {
                                                        return view().into_element();
                                                    }
                                                    super::media::media_preview_view(&path)
                                                        .into_element()
                                                })
                                            },
                                        )
                                        .otherwise(|| {
                                            let md_mode = signal(super::markdown::PreviewMode::Split);
                                            let md_scroll = signal(0f32);
                                            view()
                                                .flex_1()
                                                .w_full()
                                                .min_h(px(0.))
                                                .flex_col()
                                                .child(when(
                                                    || {
                                                        store::active_file_path().is_some_and(|p| {
                                                            super::markdown::is_markdown_path(&p)
                                                        })
                                                    },
                                                    move || super::markdown::preview_toolbar(md_mode),
                                                ))
                                                .child(
                                                    view()
                                                        .flex_1()
                                                        .w_full()
                                                        .min_h(px(0.))
                                                        .flex_row()
                                                        .child(when(
                                                            move || {
                                                                !store::active_file_path()
                                                                    .is_some_and(|p| {
                                                                        super::markdown::is_markdown_path(
                                                                            &p,
                                                                        )
                                                                    })
                                                                    || md_mode.get()
                                                                        != super::markdown::PreviewMode::Preview
                                                            },
                                                            || {
                                                                view()
                                                                    .flex_1()
                                                                    .min_w(px(0.))
                                                                    .h_full()
                                                                    .flex_col()
                                                                    .child(plugins::editor_workspace(
                                                                        super::manifest::workspace(
                                                                            each(
                                                                                store::primary_document,
                                                                                Clone::clone,
                                                                                |_, _| {
                                                                                    primary_editor_view()
                                                                                },
                                                                            ),
                                                                        ),
                                                                    ))
                                                            },
                                                        ))
                                                        .child(when(
                                                            move || {
                                                                store::active_file_path()
                                                                    .is_some_and(|p| {
                                                                        super::markdown::is_markdown_path(
                                                                            &p,
                                                                        )
                                                                    })
                                                                    && md_mode.get()
                                                                        != super::markdown::PreviewMode::Editor
                                                            },
                                                            move || {
                                                                view()
                                                                    .flex_1()
                                                                    .min_w(px(0.))
                                                                    .h_full()
                                                                    .border_l_1()
                                                                    .border_color(|| theme().border)
                                                                    .child(dynamic(move || {
                                                                        let Some((path, content)) =
                                                                            store::active_file_snapshot()
                                                                        else {
                                                                            return view()
                                                                                .into_element();
                                                                        };
                                                                        super::markdown::markdown_preview_view(
                                                                            path,
                                                                            std::sync::Arc::from(
                                                                                content.as_str(),
                                                                            ),
                                                                            md_scroll,
                                                                        )
                                                                        .into_element()
                                                                    }))
                                                            },
                                                        )),
                                                )
                                        }),
                                    ),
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
            move || store::active_file_index().is_none(),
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

fn inline_debug_labels() -> Vec<EditorDecoration> {
    store::active_inline_debug_values()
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
                            nsh_base::button()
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

fn primary_editor_view() -> impl IntoElement {
    let editor_ref = EditorTarget::Primary.mount();
    let source = computed(store::active_content);
    let focused = super::find::source_focus(EditorTarget::Primary);
    reveal_on_keyboard(EditorTarget::Primary, focused);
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
    let syntax = EditorTarget::Primary.syntax();
    let coverage = store::coverage_decorations(false);
    let hypium = store::testing::decorations(false);
    let debug_marks = computed(|| (store::active_points(), store::active_debug_paused_line()));
    let jump_ref = editor_ref;
    let _jump_poll = set_interval(Duration::from_millis(60), move || {
        if let Some((line, col)) = store::take_pending_jump() {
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
                plugins::editor_menu_at(EditorTarget::Primary, pos, ev.page_position);
            }
        })
        .on_mouse_leave(|_: &MouseEvent| store::schedule_clear_hover_tooltip())
        .relative()
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(super::find::bar(EditorTarget::Primary))
        .font_feature_settings(font_features(false))
        .style_when(
            || store::editor_pref(|p| p.ligatures),
            |s| s.font_feature_settings(font_features(true)),
        )
        .child(
            editor()
                .auto_focus(store::focus_binding())
                .test_id("workspace-editor")
                .classes(crate::theme::editor_classes())
                .bg(|| crate::theme::role("editor-background"))
                .text_color(|| crate::theme::role("editor-foreground"))
                .font_family(|| {
                    store::editor_pref(|p| {
                        (!p.editor_font.is_empty())
                            .then(|| SharedString::from(p.editor_font.clone()))
                    })
                })
                .font_size(|| store::editor_pref(|p| px(f32::from(p.font_size))))
                .line_height(|| {
                    store::editor_pref(|p| {
                        px(f32::from(p.font_size) * f32::from(p.line_height_percent) / 100.)
                    })
                })
                .tab_size(|| Some(store::format::indent(false).0))
                .hard_tabs(|| Some(!store::format::indent(false).1))
                .read_only(|| store::format::locked(false))
                .soft_wrap(|| store::editor_pref(|p| p.wrap))
                .component_ref(&editor_ref)
                .search(|| super::find::query(EditorTarget::Primary))
                .on_search_change(|r: &nsh_base::editor::EditorSearchResult| {
                    super::find::result(EditorTarget::Primary, r)
                })
                .flex_1()
                .w_full()
                .h_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .value(move || Some(store::format::display(source.get())))
                .language(move || Some(store::active_editor_language()))
                .diagnostics(move || to_editor_diagnostics(store::active_file_diagnostics()))
                .decorations(move || {
                    let (breakpoints, paused_line) = debug_marks.get();
                    let mut decorations = coverage.get();
                    decorations.extend(hypium.get());
                    decorations.extend(to_editor_decorations(breakpoints, paused_line));
                    decorations.extend(syntax.get());
                    decorations.extend(plugins::annotations::decorations());
                    decorations.extend(super::navigation::marks(false));
                    decorations.extend(store::rename_ranges().into_iter().map(|r| {
                        let pos = |p: TextPosition| EditorPosition::new(p.line, p.column);
                        let mut mark = EditorDecoration::default();
                        mark.range = EditorRange::new(pos(r.start), pos(r.end));
                        mark.class = Some("bg-blue-500/20 underline".into());
                        mark
                    }));
                    decorations.extend(store::git::decorations(false));
                    decorations.extend(hint_labels(false));
                    decorations.extend(inline_debug_labels());
                    decorations.extend(store::vision::decorations(false));
                    decorations
                })
                .blocks(|| {
                    let mut blocks = plugins::annotations::blocks();
                    blocks.extend(store::vision::blocks(false));
                    blocks.extend(crate::panels::testing::lenses(false));
                    blocks
                })
                .render_block(|block| {
                    if block.id.starts_with("vision:") {
                        store::vision::render(false, block)
                    } else if block.id.starts_with("hypium:") {
                        crate::panels::testing::render_lens(block)
                    } else {
                        plugins::annotations::render(block)
                    }
                })
                .fold_ranges(move || {
                    Some(
                        store::active_folding_ranges()
                            .into_iter()
                            .map(|range| EditorFoldRange::new(range.start_line, range.end_line))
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
                    EditorTarget::Primary.focused()
                })
                .on_blur(move || focused.set(false))
                .on_context_menu(|event: &EditorContextMenuEvent| {
                    plugins::editor_menu(EditorTarget::Primary, event);
                })
                .on_change(move |next: &SharedString| {
                    EditorTarget::Primary.changed(None);
                    store::update_active_content(store::vision::edit(false, next));
                })
                .on_selection_change(move |selections: &Vec<EditorSelection>| {
                    EditorTarget::Primary.changed(Some(selections));
                    if let Some(primary) = selections.last() {
                        store::vision::moved(false, primary.head);
                        store::set_editor_cursor(primary.head.line, primary.head.column);
                        store::set_editor_cursor_pos(
                            primary.head.line.saturating_add(1),
                            primary.head.column.saturating_add(1),
                        );
                        store::refresh_signature_help();
                    }
                })
                .on_code_action_request(move |req: &EditorCodeActionRequest| {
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
                                    ed_item.kind = Some(to_editor_completion_kind(item.kind));
                                    ed_item.detail = item.detail.map(Into::into);
                                    ed_item.documentation = item.documentation.map(Into::into);
                                    ed_item.insert_text = item.insert_text.map(Into::into);
                                    ed_item.filter_text = item.filter_text.map(Into::into);
                                    ed_item.sort_text = item.sort_text.map(Into::into);
                                    ed_item.range = item.range.map(|range| {
                                        EditorRange::new(
                                            EditorPosition::new(
                                                range.start.line,
                                                range.start.column,
                                            ),
                                            EditorPosition::new(range.end.line, range.end.column),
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
                    store::lookup_definition_async(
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
                    store::request_hover(
                        ev.position.line,
                        ev.position.column,
                        &diagnostics,
                        ev.page_position.x.0,
                        ev.page_position.y.0,
                    );
                })
                .on_hover_end(store::schedule_clear_hover_tooltip)
                .on_line_number_press(move |line0: &u32| {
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
        .child(when(
            move || cond_popover.with(|c| c.is_some()),
            move || condition_popover(cond_popover),
        ))
        .child(when(
            move || {
                store::signature_help().is_some()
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

pub(super) fn split_editor_view() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .style_when(
            move || store::split_mode() == Some(SplitDirection::Right),
            |s| s.border_l_1().border_color(move || theme().border),
        )
        .style_when(
            move || store::split_mode() == Some(SplitDirection::Down),
            |s| s.border_t_1().border_color(move || theme().border),
        )
        .child(
            view()
                .h(px(28.0))
                .w_full()
                .min_w(px(0.0))
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_between()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text(store::split_file_title)
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(12.0))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().foreground),
                )
                .child(when(store::is_split_file_dirty, unsaved_indicator))
                .child(
                    nsh_base::button()
                        .accessibility_label(tr("editor.close_split"))
                        .on_press(store::close_split)
                        .w(px(20.0))
                        .h(px(20.0))
                        .items_center()
                        .justify_center()
                        .rounded(px(3.0))
                        .hover(|s| s.bg(move || theme().accent))
                        .child(lucide_icon(Lucide::X, 11.0, move || {
                            color(theme().muted_foreground)
                        })),
                ),
        )
        .child(
            when(
                || store::split_media_path().is_some(),
                || {
                    dynamic(|| {
                        let Some(path) = store::split_media_path() else {
                            return view().into_element();
                        };
                        super::media::preview::<true>(&path).into_element()
                    })
                },
            )
            .otherwise(split_text_view),
        )
}

fn split_text_view() -> impl IntoElement {
    let editor_ref = EditorTarget::Split.mount();
    let source = computed(store::split_content);
    let focused = super::find::source_focus(EditorTarget::Split);
    reveal_on_keyboard(EditorTarget::Split, focused);
    let syntax = EditorTarget::Split.syntax();
    let coverage = store::coverage_decorations(true);
    let hypium = store::testing::decorations(true);
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex_col()
        .on_context_menu(move |ev: &ContextMenuEvent| {
            let pos = editor_ref
                .api::<EditorApi>()
                .and_then(|api| api.selections().last().map(|s| s.head))
                .unwrap_or_default();
            plugins::editor_menu_at(EditorTarget::Split, pos, ev.page_position);
        })
        .child(super::find::bar(EditorTarget::Split))
        .font_feature_settings(font_features(false))
        .style_when(
            || store::editor_pref(|p| p.ligatures),
            |s| s.font_feature_settings(font_features(true)),
        )
        .child(
            editor()
                .classes(crate::theme::editor_classes())
                .bg(|| crate::theme::role("editor-background"))
                .text_color(|| crate::theme::role("editor-foreground"))
                .font_family(|| {
                    store::editor_pref(|p| {
                        (!p.editor_font.is_empty())
                            .then(|| SharedString::from(p.editor_font.clone()))
                    })
                })
                .font_size(|| store::editor_pref(|p| px(f32::from(p.font_size))))
                .line_height(|| {
                    store::editor_pref(|p| {
                        px(f32::from(p.font_size) * f32::from(p.line_height_percent) / 100.)
                    })
                })
                .tab_size(|| Some(store::format::indent(true).0))
                .hard_tabs(|| Some(!store::format::indent(true).1))
                .read_only(|| store::format::locked(true))
                .soft_wrap(|| store::editor_pref(|p| p.wrap))
                .component_ref(&editor_ref)
                .search(|| super::find::query(EditorTarget::Split))
                .on_search_change(|r: &nsh_base::editor::EditorSearchResult| {
                    super::find::result(EditorTarget::Split, r)
                })
                .decorations(move || {
                    let mut decorations = coverage.get();
                    decorations.extend(hypium.get());
                    decorations.extend(super::navigation::marks(true));
                    decorations.extend(store::git::decorations(true));
                    decorations.extend(hint_labels(true));
                    decorations.extend(store::vision::decorations(true));
                    decorations.extend(syntax.get());
                    decorations
                })
                .blocks(|| {
                    let mut blocks = store::vision::blocks(true);
                    blocks.extend(crate::panels::testing::lenses(true));
                    blocks
                })
                .render_block(|block| {
                    if block.id.starts_with("vision:") {
                        store::vision::render(true, block)
                    } else {
                        crate::panels::testing::render_lens(block)
                    }
                })
                .on_focus(move || {
                    focused.set(true);
                    EditorTarget::Split.focused()
                })
                .on_blur(move || focused.set(false))
                .on_context_menu(|event: &EditorContextMenuEvent| {
                    plugins::editor_menu(EditorTarget::Split, event);
                })
                .on_selection_change(|selections: &Vec<EditorSelection>| {
                    EditorTarget::Split.changed(Some(selections));
                    if let Some(primary) = selections.last() {
                        store::vision::moved(true, primary.head);
                    }
                })
                .flex_1()
                .w_full()
                .h_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .value(move || Some(store::format::display(source.get())))
                .language(move || Some(store::split_editor_language()))
                .accessibility_label(tr("editor.split_code_editor"))
                .on_change(move |next: &SharedString| {
                    EditorTarget::Split.changed(None);
                    store::update_split_content(store::vision::edit(true, next));
                }),
        )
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
