//! Debug tool window. Adapter references are only valid for one pause.
mod inspect;
mod sessions;
#[cfg(test)]
mod tests;
use super::console;
use crate::{
    controls::{
        button, command_button, context_submenu, icon_button, icon_menu, icon_menu_check_action,
        icon_menu_radio_action, lucide_icon, menu_action, menu_divider, popup_menu,
        secondary_button, text_field, with_context_menu,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    store,
    windows::breakpoints,
};
use nsh_base::{h_resizable, resizable_panel, theme};
use nsh_core::{LineHeight, prelude::*};
use open_deveco_core::{DebugSessionStatus as Status, DebugVariable};
use std::path::PathBuf;

fn paused() -> bool {
    store::can_resume()
}
fn running() -> bool {
    store::can_pause()
}

fn row() -> View {
    view().min_w(px(0.)).flex_row().items_center().gap_1()
}
fn pane() -> View {
    view()
        .w_full()
        .h_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex_col()
        .text_color(|| theme().foreground)
}
fn heading(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .min_w(px(0.))
        .truncate()
        .px_2()
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(|| theme().muted_foreground)
}

fn command(icon: Lucide, key: &'static str, enabled: fn() -> bool, run: fn()) -> impl IntoElement {
    command_button(icon, key, || false, run).disabled(move || !enabled())
}

fn engines() -> impl IntoElement {
    use open_deveco_core::DebugBackendKind;
    when(
        || store::read_debug(|s| s.peer_status.is_some()).unwrap_or(false),
        || {
            row().children([(false, "attach.arkts"), (true, "attach.native")].map(
                |(native, label)| {
                    let selected = move || {
                        store::read_debug(|s| (s.backend == DebugBackendKind::LldbDap) == native)
                            .unwrap_or(false)
                    };
                    button()
                        .selected(selected)
                        .on_press(move || store::select_debug_engine(native))
                        .h(px(24.))
                        .px_2()
                        .rounded(px(4.))
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(|| theme().sidebar_accent))
                        .style_when(selected, |s| s.bg(|| theme().accent))
                        .child(
                            text(move || {
                                store::read_debug(|s| {
                                    let label = nsh_core::t!(label);
                                    let active = (s.backend == DebugBackendKind::LldbDap) == native;
                                    let status = if active {
                                        Some(&s.status)
                                    } else {
                                        s.peer_status.as_ref()
                                    };
                                    if matches!(status, Some(Status::Paused { .. })) {
                                        format!("{} · {}", label, nsh_core::t!("attach.paused"))
                                    } else {
                                        label.to_string()
                                    }
                                })
                                .unwrap_or_default()
                            })
                            .text_size(px(12.)),
                        )
                },
            ))
        },
    )
}

fn debug_status() -> impl IntoElement {
    text(|| -> SharedString {
        match store::read_debug(|s| s.status.clone()) {
            None => nsh_core::t!("panels.debug_idle"),
            Some(Status::Starting) => nsh_core::t!("debugger.starting"),
            Some(Status::Running) => nsh_core::t!("debugger.running"),
            Some(Status::Paused { reason, .. }) => {
                format!("{} · {reason}", nsh_core::t!("debugger.paused"))
            }
            Some(Status::Stopped) => nsh_core::t!("debugger.stopped"),
            Some(Status::Error(_)) => nsh_core::t!("status.debug_failed"),
        }
        .into()
    })
    .truncate()
    .test_id("debugger.status")
    .max_w(px(160.))
    .text_size(px(11.5))
    .text_color(|| {
        if store::debug_phase() == Some("failed") {
            theme().destructive
        } else {
            theme().muted_foreground
        }
    })
}

fn evaluate(console: Signal<bool>, compact: bool) -> View {
    row()
        .test_id("debugger.evaluate")
        .style_when(move || !compact, |s| s.flex_shrink_0())
        .child(
            text_field()
                .w(px(158.))
                .style_when(move || compact, |s| s.flex_1().min_w(px(0.)))
                .value(store::debug_eval_input)
                .on_change(|v: &str| store::set_debug_eval_input(v.into()))
                .on_submit(move |_: &str| {
                    if paused() {
                        console.set(true);
                        store::debug_evaluate_expr()
                    }
                })
                .placeholder(tr_string("panels.debug_eval_placeholder")),
        )
        .child(
            secondary_button(tr("panels.debug_evaluate"), move || {
                console.set(true);
                store::debug_evaluate_expr()
            })
            .disabled(|| !paused()),
        )
        .child(when(move || compact, debug_status))
}

fn session_actions() -> View {
    row()
        .child(
            command_button(
                Lucide::RotateCw,
                "run_tabs.rerun",
                || false,
                store::debug_sessions::rerun,
            )
            .test_id("debugger.rerun")
            .disabled(|| !store::debug_sessions::can_rerun()),
        )
        .child(
            command_button(
                Lucide::CircleSlash,
                "run_tabs.mute",
                store::breakpoints_muted,
                store::mute_breakpoints,
            )
            .test_id("debugger.mute-breakpoints")
            .disabled(|| !store::can_mute_breakpoints()),
        )
        .child(
            command_button(
                Lucide::RefreshCw,
                "debugger.apply",
                || false,
                store::apply_changes,
            )
            .test_id("debugger.apply")
            .disabled(|| !store::can_reload()),
        )
}

fn plugin_adapters_menu() -> impl IntoElement {
    popup_menu()
        .trigger(
            button()
                .test_id("debugger.plugin_adapters")
                .accessibility_label(tr("ai.plugin_dap_adapters"))
                .focusable(true)
                .h(px(24.))
                .px_2()
                .flex_row()
                .items_center()
                .gap_1()
                .rounded(px(4.))
                .hover(|v| v.bg(|| theme().sidebar_accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .child(lucide_icon(Lucide::Plug, 12., || {
                    color(theme().muted_foreground)
                }))
                .child(lucide_icon(Lucide::ChevronDown, 11., || {
                    color(theme().muted_foreground)
                })),
        )
        .child(dynamic(|| {
            let mut items: Vec<AnyElement> = Vec::new();
            for spec in store::plugin_debug_adapters() {
                let plugin_id = spec.plugin_id.clone();
                let adapter_name = spec.adapter_name.clone();
                let label = format!("{} ({})", spec.adapter_name, spec.plugin_id);
                items.push(
                    menu_action(label.clone(), move || {
                        store::start_plugin_debug_adapter(&plugin_id, &adapter_name, &label);
                    })
                    .into_element(),
                );
            }
            for loc in store::plugin_debug_locators() {
                let plugin_id = loc.plugin_id.clone();
                let locator_name = loc.locator_name.clone();
                let label = format!("@locator: {} ({})", loc.locator_name, loc.plugin_id);
                items.push(
                    menu_action(label.clone(), move || {
                        store::start_plugin_debug_locator(&plugin_id, &locator_name, &label);
                    })
                    .into_element(),
                );
            }
            items
        }))
}

fn toolbar(console: Signal<bool>) -> impl IntoElement {
    // Keep the close button reachable when a second dock takes half the width.
    let narrow = signal(false);
    let buttons = row()
        .flex_shrink_0()
        .child(engines())
        .child(command(
            Lucide::Play,
            "debugger.resume",
            paused,
            store::debug_continue,
        ))
        .child(command(
            Lucide::Pause,
            "panels.debug_pause",
            running,
            store::debug_pause,
        ))
        .child(command(
            Lucide::Square,
            "panels.debug_stop",
            store::can_stop_debugging,
            store::stop_debugging,
        ))
        .child(command(
            Lucide::StepForward,
            "panels.debug_step_over",
            paused,
            store::debug_step_over,
        ))
        .child(command(
            Lucide::ArrowDownToLine,
            "panels.debug_step_into",
            paused,
            store::debug_step_into,
        ))
        .child(
            command_button(
                Lucide::ChevronsDown,
                "run_tabs.force_step",
                || false,
                store::force_step_into,
            )
            .test_id("debugger.force-step-into")
            .disabled(|| !store::can_force_step_into()),
        )
        .child(
            command_button(
                Lucide::ArrowDown,
                "debugger.smart",
                || false,
                store::smart_step,
            )
            .test_id("debugger.smart")
            .disabled(|| !store::can_smart_step())
            .tooltip(crate::controls::hint_tooltip_dynamic_key(|| {
                if paused() && !store::can_smart_step() {
                    "debug_capabilities.no_targets"
                } else {
                    "debugger.smart"
                }
            })),
        )
        .child(command(
            Lucide::ArrowUpFromLine,
            "panels.debug_step_out",
            paused,
            store::debug_step_out,
        ))
        .child(command(
            Lucide::Crosshair,
            "debugger.cursor",
            paused,
            store::run_to_cursor,
        ))
        .child(
            command_button(
                Lucide::RotateCcw,
                "debugger.restart",
                || false,
                store::restart_current,
            )
            .test_id("debugger.reset-frame")
            .disabled(|| !store::can_restart()),
        )
        .child(when(store::can_jump, || {
            command(
                Lucide::ArrowUpRight,
                "debugger.goto",
                store::can_jump,
                store::jump_to_cursor,
            )
        }))
        .child(
            crate::controls::command_button(
                Lucide::Calculator,
                "debugger.evaluate",
                crate::windows::evaluate::is_open,
                crate::windows::evaluate::open,
            )
            .test_id("debugger.evaluate_dialog")
            .disabled(|| !paused()),
        )
        .child(
            crate::controls::command_button(
                Lucide::CircleDot,
                "debugger.view",
                breakpoints::is_open,
                breakpoints::open,
            )
            .test_id("debugger.view"),
        )
        .child(when(move || !narrow.get(), session_actions))
        .child(
            button()
                .on_press(move || console.set(false))
                .px_2()
                .h(px(25.))
                .flex_row()
                .items_center()
                .justify_center()
                .gap_1()
                .rounded(px(4.))
                .hover(|v| v.bg(|| theme().sidebar_accent))
                .style_when(move || !console.get(), |v| v.bg(|| theme().accent))
                .focus_visible(|v| v.outline(px(2.)).outline_color(|| theme().ring))
                .child(lucide_icon(Lucide::Bug, 12., || {
                    color(theme().muted_foreground)
                }))
                .child(text(tr("debugger.debugger")).text_size(px(12.))),
        )
        .child(
            button()
                .on_press(move || console.set(true))
                .px_2()
                .h(px(25.))
                .flex_row()
                .items_center()
                .justify_center()
                .gap_1()
                .rounded(px(4.))
                .hover(|v| v.bg(|| theme().sidebar_accent))
                .style_when(move || console.get(), |v| v.bg(|| theme().accent))
                .focus_visible(|v| v.outline(px(2.)).outline_color(|| theme().ring))
                .child(lucide_icon(Lucide::Terminal, 12., || {
                    color(theme().muted_foreground)
                }))
                .child(text(tr("debugger.console")).text_size(px(12.))),
        )
        .child(when(
            || {
                !store::plugin_debug_adapters().is_empty()
                    || !store::plugin_debug_locators().is_empty()
            },
            plugin_adapters_menu,
        ))
        .child(when(move || !narrow.get(), debug_status));
    view()
        .w_full()
        .min_w(px(0.))
        .flex_shrink_0()
        .flex_col()
        .bg(|| theme().sidebar)
        .border_b_1()
        .border_color(|| theme().border)
        .on_layout(move |b: &Bounds<Points>| narrow.set(b.size.width.0 < 920.))
        .child(
            super::tool_header()
                .gap_1p5()
                .child(super::panel_title(store::BottomTab::Debug))
                .child(
                    scroll()
                        .horizontal()
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(32.))
                        .child(buttons),
                )
                .child(when(
                    move || !narrow.get(),
                    move || evaluate(console, false),
                ))
                .child(super::hide_tool()),
        )
        .child(when(
            move || narrow.get(),
            move || {
                row()
                    .w_full()
                    .px_2p5()
                    .pb_1()
                    .child(session_actions())
                    .child(evaluate(console, true).flex_1())
            },
        ))
}

use open_deveco_core::{DebugStackFrame, VariableDisplayOptions as Display};
fn option(key: &'static str, field: fn(&mut Display) -> &mut bool) -> impl IntoElement {
    icon_menu_check_action(
        move || {
            let mut options = store::variable_display();
            *field(&mut options)
        },
        tr(key),
        move || store::toggle_display(field),
    )
    .disabled(|| !store::debug_active())
}
fn frame_label(f: &DebugStackFrame, d: Display) -> String {
    let mut name = f.name.clone();
    if !d.parameter_types
        && let Some(end) = name.rfind(')')
        && let Some(start) = name[..end].rfind('(')
    {
        name.replace_range(start + 1..end, "");
    }
    if d.module_name
        && let Some(module) = &f.module
    {
        name = format!("{module}!{name}");
    }
    if d.source_name
        && let Some(path) = f.file.as_ref().and_then(|p| p.file_name())
    {
        name.push_str(&format!("  {}", path.to_string_lossy()));
    }
    format!("{name}:{}", f.line)
}
#[cfg(test)]
fn variable_label(var: &DebugVariable, d: Display) -> String {
    store::format_value(
        &var.value,
        var.var_type.as_deref(),
        d,
        store::ValueViewMode::Default,
    )
}

// Unlike raw key notifications, focus-scoped bindings are delivered by
// all desktop hosts. Remove them when the row loses focus to a menu or input.
fn arrow_keys(
    focused: Signal<bool>,
    keys: [&'static str; 2],
    handle: impl Fn(bool) + Copy + 'static,
) {
    effect(move || {
        if focused.get() {
            for (index, key) in keys.into_iter().enumerate() {
                nsh_core::element::on_key_with(
                    key,
                    nsh_core::element::KeyOptions {
                        for_focus: true,
                        repeat: true,
                        ..Default::default()
                    },
                    move |_| handle(index == 1),
                );
            }
        }
    });
}

fn check_action(
    label_key: &'static str,
    checked: fn() -> bool,
    run: fn(),
) -> nsh_base::MenuItemElement {
    icon_menu_check_action(checked, tr(label_key), run)
}

fn can_disassemble() -> bool {
    store::read_debug(|s| {
        s.backend == open_deveco_core::DebugBackendKind::LldbDap
            && matches!(s.status, Status::Paused { .. })
    })
    .unwrap_or(false)
}

fn stack_display_menu() -> Vec<AnyElement> {
    vec![
        menu_action(tr("debugger.copy_stack"), store::copy_stack).into_element(),
        menu_action(tr("debugger.export_threads"), store::open_thread_dump).into_element(),
        menu_divider().into_element(),
        check_action(
            "debugger.show_arkts_frame",
            store::show_arkts_stack_frame,
            store::toggle_show_arkts_stack_frame,
        )
        .into_element(),
        check_action(
            "debugger.hide_library_frames",
            store::hide_library_frames,
            store::toggle_hide_library_frames,
        )
        .into_element(),
        menu_divider().into_element(),
        option("debugger.parameters", |d| &mut d.parameter_types).into_element(),
        option("debugger.modules", |d| &mut d.module_name).into_element(),
        option("debugger.sources", |d| &mut d.source_name).into_element(),
    ]
}

fn frames() -> impl IntoElement {
    let threads = computed(|| store::read_debug(|s| s.threads.clone()).unwrap_or_default());
    // A selection or a display option must not tear down the focused row.
    let stack = computed(|| {
        let view = store::debug_view();
        store::read_debug(|s| {
            let frames = s
                .frames
                .iter()
                .enumerate()
                .filter(|(_, f)| store::frame_visible(s, &view, f))
                .map(|(index, f)| (index, f.clone()))
                .collect::<Vec<_>>();
            (
                s.session_id.clone(),
                s.active_thread_id,
                frames,
                s.capabilities.restart_frame,
            )
        })
        .unwrap_or_default()
    });
    pane()
        .child(
            row()
                .h(px(29.))
                .child(heading("panels.debug_frames"))
                .child(
                    popup_menu()
                        .trigger(
                            row()
                                .flex_1()
                                .test_id("debugger.threads")
                                .accessible(true)
                                .focusable(true)
                                .label(tr("debugger.threads"))
                                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                                .px_1()
                                .rounded(px(4.))
                                .hover(|v| v.bg(|| theme().accent))
                                .child(
                                    text(move || -> SharedString {
                                        let id =
                                            store::read_debug(|s| s.active_thread_id).flatten();
                                        threads
                                            .get()
                                            .into_iter()
                                            .find(|t| Some(t.id) == id)
                                            .map(|t| t.name)
                                            .unwrap_or_else(|| nsh_core::t!("debugger.threads"))
                                            .into()
                                    })
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(12.)),
                                )
                                .child(lucide_icon(Lucide::ChevronDown, 12., || {
                                    color(theme().muted_foreground)
                                })),
                        )
                        .child(dynamic(move || {
                            threads
                                .get()
                                .into_iter()
                                .map(|t| {
                                    menu_action(format!("{} · {}", t.name, t.id), move || {
                                        store::switch_thread(t.id)
                                    })
                                    .into_element()
                                })
                                .collect::<Vec<_>>()
                        })),
                )
                .child(
                    icon_menu(Lucide::EllipsisVertical, "debugger.call_stack_options", 24.)
                        .children(stack_display_menu()),
                ),
        )
        .child(scroll().flex_1().min_h(px(0.)).child(dynamic(move || {
            let (_, _, frames, restart) = stack.get();
            let mut list = view().w_full().p_1().flex_col();
            if frames.is_empty() {
                return list.child(heading("debugger.no_frames"));
            }
            let cursor = signal(None::<usize>);
            let targets = stored(
                frames
                    .iter()
                    .map(|_| (element_ref(), signal(false)))
                    .collect::<Vec<_>>(),
            );
            let navigate = move |index: usize| {
                let Some((_, frame)) = stack.get_untracked().2.get(index).cloned() else {
                    return;
                };
                let (anchor, focused) = targets.with(|items| items[index]);
                anchor.focus();
                anchor.reveal(Default::default());
                store::preview_stack_frame(&frame, focused);
            };
            let count = frames.len();
            for (visible_index, (original_index, frame)) in frames.into_iter().enumerate() {
                let (anchor, focused) = targets.with(|items| items[visible_index]);
                anchor.on_focus_in(move || {
                    focused.set(true);
                    cursor.set(Some(visible_index));
                });
                anchor.on_focus_out(move || {
                    focused.set(false);
                    if cursor.get_untracked() == Some(visible_index) {
                        cursor.set(None);
                    }
                });
                arrow_keys(focused, ["up", "down"], move |down| {
                    if down && visible_index + 1 < count {
                        navigate(visible_index + 1);
                    } else if !down && visible_index > 0 {
                        navigate(visible_index - 1);
                    }
                });
                let id = frame.id;
                let at = move || {
                    store::read_debug(|s| s.frames.iter().find(|f| f.id == id).cloned()).flatten()
                };
                let active = move || {
                    cursor.get().map_or_else(
                        || store::read_debug(|s| s.selected_frame_id).flatten() == Some(id),
                        |pos| pos == visible_index,
                    )
                };
                let b = view()
                    .role(AccessibilityRole::Button)
                    .accessible(true)
                    .focusable(true)
                    .focus_visible(|v| v.outline(px(2.)).outline_color(|| theme().ring))
                    .element_ref(&anchor)
                    .test_id(&format!("debugger.frame-{original_index}"))
                    .accessibility_state(move || AccessibilityState {
                        selected: active(),
                        ..Default::default()
                    })
                    .w_full()
                    .px_2()
                    .h(px(23.))
                    .justify_center()
                    .rounded(px(4.))
                    .hover(|v| v.bg(|| theme().accent))
                    .style_when(active, |v| v.bg(|| theme().accent))
                    .on_press(move || navigate(visible_index))
                    .child(
                        text(move || {
                            at().map(|f| {
                                use open_deveco_core::FrameOrigin;
                                let engine = match f.origin {
                                    FrameOrigin::ArkTs => "ArkTS".into(),
                                    FrameOrigin::Native => "Native".into(),
                                    FrameOrigin::Async => nsh_core::t!("debugger.async_frame"),
                                    FrameOrigin::Adapter => "DAP".into(),
                                };
                                if f.line > 0 {
                                    format!(
                                        "[{engine}] {}",
                                        frame_label(&f, store::variable_display())
                                    )
                                } else if let Some(pc) = &f.instruction_pointer {
                                    format!("[{engine}] {}  {pc}", f.name)
                                } else {
                                    format!("[{engine}] {}", f.name)
                                }
                            })
                            .unwrap_or_default()
                        })
                        .truncate()
                        .text_size(px(12.)),
                    );
                let mut menu = Vec::new();
                if restart {
                    menu.push(
                        menu_action(tr("debugger.restart"), move || store::restart_frame(id))
                            .disabled(move || {
                                !paused()
                                    || at().is_none_or(|f| {
                                        !f.can_restart
                                            || f.id < 0
                                            || f.origin == open_deveco_core::FrameOrigin::Async
                                    })
                            })
                            .into_element(),
                    );
                }
                let jump_file = frame.file.clone();
                let jump_line = frame.line;
                let jump_column = frame.column;
                let can_jump = jump_file.is_some() && jump_line > 0;
                menu.push(
                    menu_action(tr("debugger.jump_to_source"), move || {
                        if let Some(path) = jump_file.clone() {
                            store::debug_select_frame(id, Some(path), jump_line, jump_column);
                        }
                    })
                    .disabled(move || !can_jump)
                    .into_element(),
                );
                menu.push(
                    menu_action(tr("debugger.show_disassembly"), move || {
                        store::open_disassembly_at_frame(id)
                    })
                    .disabled(move || !can_disassemble())
                    .into_element(),
                );
                menu.push(menu_divider().into_element());
                menu.push(
                    menu_action(tr("debugger.cursor"), store::run_to_cursor)
                        .disabled(|| !paused())
                        .into_element(),
                );
                menu.push(
                    menu_action(tr("debugger.force_cursor"), store::force_to_cursor)
                        .disabled(|| !paused())
                        .into_element(),
                );
                menu.push(menu_divider().into_element());
                menu.extend(stack_display_menu());
                // ContextMenu installs its own ref on the trigger. Keep the
                // keyboard target's ref on a separate node.
                list = list.child(with_context_menu(view().w_full().child(b), menu));
            }
            list
        })))
}

fn disclosure(name: &str, open: Signal<bool>, toggle: impl Fn() + 'static) -> impl IntoElement {
    button()
        .accessibility_label(crate::controls::disclosure_label(name.to_owned()))
        .expanded(move || Some(open.get()))
        .on_press(toggle)
        .w(px(16.))
        .h(px(20.))
        .justify_center()
        .items_center()
        .rounded(px(3.))
        .hover(|v| v.bg(|| theme().sidebar_accent))
        .focus_visible(|v| v.outline(px(2.)).outline_color(|| theme().ring))
        .child(lucide_icon(
            move || {
                if open.get() {
                    Lucide::ChevronDown
                } else {
                    Lucide::ChevronRight
                }
            },
            12.,
            || color(theme().muted_foreground),
        ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowKind {
    Watch,
    Variable,
    Eval,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditAction {
    WatchExpression,
    VariableValue,
    ToggleExpand,
}

fn double_click_action(kind: RowKind, writable_value: bool) -> EditAction {
    match kind {
        RowKind::Watch => EditAction::WatchExpression,
        RowKind::Variable if writable_value => EditAction::VariableValue,
        RowKind::Variable | RowKind::Eval => EditAction::ToggleExpand,
    }
}

fn variable_matches(v: &DebugVariable, query: &str) -> bool {
    query.is_empty()
        || v.name.to_ascii_lowercase().contains(query)
        || v.value.to_ascii_lowercase().contains(query)
        || v.var_type
            .as_deref()
            .is_some_and(|t| t.to_ascii_lowercase().contains(query))
}

pub(crate) fn variable_tree_row(var: DebugVariable, revision: u64, depth: usize) -> AnyElement {
    let path = var.name.clone();
    variable(var, 0, revision, depth, RowKind::Eval, path, None)
}

pub(crate) fn variable_tree_row_at(
    var: DebugVariable,
    revision: u64,
    depth: usize,
    source: Option<(PathBuf, u32, u32)>,
) -> AnyElement {
    let path = var.name.clone();
    variable(var, 0, revision, depth, RowKind::Eval, path, source)
}

fn join_variable_path(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        return name.to_owned();
    }
    if name == parent
        || name.starts_with(&format!("{parent}."))
        || name.starts_with(&format!("{parent}["))
    {
        return name.to_owned();
    }
    if name.starts_with('[') || name.starts_with('(') {
        return format!("{parent}{name}");
    }
    if !name.is_empty() && name.chars().all(|c| c.is_ascii_digit()) {
        return format!("{parent}[{name}]");
    }
    if parent.ends_with('.') || parent.ends_with("->") {
        return format!("{parent}{name}");
    }
    format!("{parent}.{name}")
}

fn format_action(
    mode: store::ValueViewMode,
    key: &'static str,
    view_mode: Signal<store::ValueViewMode>,
) -> AnyElement {
    icon_menu_radio_action(
        move || view_mode.get() == mode,
        tr(key),
        move || view_mode.set(mode),
    )
    .into_element()
}

fn children_filtered(
    parent: i64,
    revision: u64,
    depth: usize,
    filter: Option<Signal<String>>,
    kind: RowKind,
    parent_path: String,
    hint: Option<(PathBuf, u32, u32)>,
) -> AnyElement {
    let data = computed(move || {
        store::read_debug(|s| {
            if s.revision == revision {
                s.children.get(&parent).cloned()
            } else {
                None
            }
        })
        .flatten()
    });
    let query = computed(move || {
        filter
            .map(|f| f.with(|s| s.trim().to_ascii_lowercase()))
            .unwrap_or_default()
    });
    dynamic(move || {
        let mut list = view().w_full().flex_col();
        let Some(vars) = data.get() else {
            return list.child(heading("debugger.no_variables"));
        };
        if vars.is_empty() {
            return list.child(heading("debugger.no_variables"));
        }
        let mut matches = Vec::new();
        for var in vars {
            // Mount controls once per pause and parent. Hiding a filtered
            // row keeps its expansion and any edit that has not been applied.
            let child_path = join_variable_path(&parent_path, &var.name);
            let child_hint = hint.clone();
            let child = untracked(|| {
                variable(
                    var.clone(),
                    parent,
                    revision,
                    depth,
                    kind,
                    child_path,
                    child_hint,
                )
            });
            if filter.is_none() {
                list = list.child(child);
            } else {
                let visible = computed(move || query.with(|q| variable_matches(&var, q)));
                matches.push(visible);
                list = list.child(
                    view()
                        .w_full()
                        .style_when(move || !visible.get(), |v| v.hidden())
                        .child(child),
                );
            }
        }
        if !matches.is_empty() {
            list = list.child(when(
                move || !matches.iter().any(|visible| visible.get()),
                || heading("panels.search_no_matches"),
            ));
        }
        list
    })
    .into_element()
}

fn variable(
    var: DebugVariable,
    parent: i64,
    revision: u64,
    depth: usize,
    kind: RowKind,
    path: String,
    hint: Option<(PathBuf, u32, u32)>,
) -> AnyElement {
    let open = signal(false);
    let editing = signal(false);
    let format_mode = signal(store::ValueViewMode::Default);
    let offline = untracked(|| store::read_debug(|s| s.offline).unwrap_or_default());
    let writable_value = kind == RowKind::Variable && parent > 0 && !offline;
    let editable_watch = kind == RowKind::Watch;
    let action_on_dblclick = double_click_action(kind, writable_value);
    let name = var.name.clone();
    let key = name.clone();
    let anchor = element_ref();
    let child = var.variables_reference;
    let toggle = move || {
        if child <= 0 {
            return;
        }
        if !open.get_untracked() {
            store::expand_variables(child, revision)
        }
        open.set(!open.get_untracked());
    };
    if child > 0 {
        let focused = signal(false);
        anchor.on_focus_in(move || focused.set(true));
        anchor.on_focus_out(move || focused.set(false));
        arrow_keys(focused, ["left", "right"], move |expand| {
            if open.get_untracked() != expand {
                toggle();
            }
        });
    }
    let child_kind = match kind {
        RowKind::Eval => RowKind::Eval,
        RowKind::Watch | RowKind::Variable => RowKind::Variable,
    };
    let mut line = row()
        .w_full()
        .pl(px(6. + 14. * depth as f32))
        .h(px(23.))
        .hover(|v| v.bg(|| theme().accent));
    if child > 0 {
        line = line.child(disclosure(&var.name, open, toggle));
    } else {
        line = line.child(view().w(px(16.)));
    }
    let label = var.name.clone();
    let source = var.clone();
    let display = view()
        .element_ref(&anchor)
        .role(AccessibilityRole::TreeItem)
        .accessible(true)
        .focusable(true)
        .test_id(&format!("debugger.variable-{parent}-{label}"))
        .label(label.clone())
        .accessibility_state(move || AccessibilityState {
            expanded: (child > 0).then(|| open.get()),
            ..Default::default()
        })
        .flex_1()
        .min_w(px(0.))
        .h_full()
        .flex_row()
        .items_center()
        .gap_1()
        .focus(|s| s.bg(|| theme().sidebar_accent))
        .focus_visible(|v| v.outline(px(2.)).outline_color(|| theme().ring))
        // NSH dispatches Enter/Space as a press. The disclosure and Remove
        // controls are siblings and must never also activate the value.
        .on_press(move |event: &PressEvent| {
            if event.clicks == 1 {
                anchor.focus();
                return;
            }
            match action_on_dblclick {
                EditAction::WatchExpression | EditAction::VariableValue => editing.set(true),
                EditAction::ToggleExpand => toggle(),
            }
        })
        .child(
            text(label)
                .truncate()
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
        .child(
            text(move || {
                let value =
                    store::format_row_value(&source, store::variable_display(), format_mode.get());
                if value.is_empty() {
                    value
                } else {
                    format!("= {value}")
                }
            })
            .min_w(px(0.))
            .truncate()
            .text_size(px(12.))
            .text_color(crate::theme::link),
        );
    let display = view().flex_1().min_w(px(0.)).h_full().child(display);

    let mut menu = Vec::new();
    menu.push(
        menu_action(tr("debugger.set_value"), move || editing.set(true))
            .disabled(move || !writable_value)
            .into_element(),
    );
    if editable_watch {
        menu.push(menu_action(tr("debugger.edit_watch"), move || editing.set(true)).into_element());
    }
    if kind != RowKind::Watch {
        let watch_expr = path.clone();
        menu.push(
            menu_action(tr("debugger.add_watch"), move || {
                store::add_watch(watch_expr.clone())
            })
            .into_element(),
        );
    }
    let copy_value = var.clone();
    menu.push(
        menu_action(tr("debugger.copy_value"), move || {
            let value = store::copy_value_text(
                &copy_value,
                store::variable_display(),
                format_mode.get_untracked(),
            );
            crate::store::copy_text_to_clipboard("Value", value);
        })
        .into_element(),
    );
    let copy_name = name.clone();
    menu.push(
        menu_action(tr("debugger.copy_name"), move || {
            crate::store::copy_text_to_clipboard("Name", copy_name.clone());
        })
        .into_element(),
    );
    let json_var = var.clone();
    menu.push(
        menu_action(tr("debugger.copy_json"), move || {
            store::copy_variable_json(parent, json_var.clone(), revision)
        })
        .into_element(),
    );
    let view_name = name.clone();
    let view_value = var.value.clone();
    let view_type = var.var_type.clone();
    menu.push(
        menu_action(tr("debugger.view_value"), move || {
            store::open_value_viewer(view_name.clone(), view_value.clone(), view_type.clone());
        })
        .into_element(),
    );
    let compare_name = name.clone();
    let compare_value = var.value.clone();
    menu.push(
        menu_action(tr("debugger.compare_clipboard"), move || {
            store::compare_value_with_clipboard(compare_name.clone(), compare_value.clone());
        })
        .into_element(),
    );
    let eval_path = path.clone();
    menu.push(
        menu_action(tr("debugger.evaluate_expression"), move || {
            crate::windows::evaluate::open_expression(eval_path.clone());
        })
        .into_element(),
    );
    untracked(|| inspect::memory_item(&mut menu, &var, revision));
    if writable_value {
        untracked(|| inspect::watch_items(&mut menu, &name, parent, revision));
    }
    menu.push(menu_divider().into_element());
    let jump_hint = hint.clone();
    let jump_disabled = hint.clone();
    menu.push(
        menu_action(tr("debugger.jump_to_source"), move || {
            store::jump_to_debug_source(jump_hint.clone());
        })
        .disabled(move || jump_disabled.is_none() && store::selected_frame_location().is_none())
        .into_element(),
    );
    let type_hint = hint.clone();
    let type_disabled = hint.clone();
    menu.push(
        menu_action(tr("debugger.jump_to_type_source"), move || {
            store::jump_to_debug_type_source(type_hint.clone());
        })
        .disabled(move || type_disabled.is_none() && store::selected_frame_location().is_none())
        .into_element(),
    );
    menu.push(
        context_submenu(
            Some(Lucide::Hash),
            tr("debugger.view_as"),
            [
                format_action(
                    store::ValueViewMode::Hex,
                    "debugger.format_hex",
                    format_mode,
                ),
                format_action(
                    store::ValueViewMode::Decimal,
                    "debugger.format_decimal",
                    format_mode,
                ),
                format_action(
                    store::ValueViewMode::Binary,
                    "debugger.format_binary",
                    format_mode,
                ),
                format_action(
                    store::ValueViewMode::String,
                    "debugger.format_string",
                    format_mode,
                ),
            ],
        )
        .into_element(),
    );
    menu.push(menu_divider().into_element());
    menu.push(option("debugger.mute", |d| &mut d.mute).into_element());

    if editable_watch {
        let remove_name = name.clone();
        line = line
            .child(with_context_menu(display, menu))
            .child(icon_button(
                Lucide::Minus,
                tr("debugger.remove"),
                || false,
                move || {
                    let mut items = store::watches();
                    items.retain(|v| v != &remove_name);
                    store::update_watches(items)
                },
            ));
    } else {
        line = line.child(with_context_menu(display, menu));
    }
    let child_path = path;
    let child_hint = hint;
    view()
        .flex_col()
        .w_full()
        .child(line)
        .child(when(
            move || editing.get(),
            move || {
                let key = key.clone();
                let original = if editable_watch {
                    var.name.clone()
                } else {
                    var.value.clone()
                };
                let input = signal(original);
                let field = element_ref();
                let focused = signal(false);
                nsh_core::element::after_render(move || field.focus());
                field.on_focus_in(move || focused.set(true));
                field.on_focus_out(move || focused.set(false));
                let cancel = move || {
                    editing.set(false);
                    anchor.focus();
                };
                effect(move || {
                    if focused.get() {
                        crate::controls::popup_key("escape", cancel);
                    }
                });
                let commit = move || {
                    let value = input.get_untracked();
                    if !value.trim().is_empty() {
                        if editable_watch {
                            store::rename_watch(&key, value);
                        } else {
                            store::set_variable(parent, revision, key.clone(), value);
                        }
                        cancel();
                    }
                };
                let submit = commit.clone();
                row()
                    .px_2()
                    .child(
                        text_field()
                            .flex_1()
                            .min_w(px(0.))
                            .element_ref(&field)
                            .test_id(if editable_watch {
                                "debugger.watch_edit_input"
                            } else {
                                "debugger.variable_edit_input"
                            })
                            .value(move || input.get())
                            .on_change(move |v: &str| input.set(v.into()))
                            .on_submit(move |_: &str| submit()),
                    )
                    .child(icon_button(
                        Lucide::Check,
                        tr("debugger.done"),
                        || false,
                        commit,
                    ))
                    .child(icon_button(
                        Lucide::X,
                        tr("debugger.cancel"),
                        || false,
                        cancel,
                    ))
            },
        ))
        .child(when(
            move || open.get(),
            move || {
                children_filtered(
                    child,
                    revision,
                    depth + 1,
                    None,
                    child_kind,
                    child_path.clone(),
                    child_hint.clone(),
                )
            },
        ))
        .into_element()
}

fn variables() -> impl IntoElement {
    let filter = signal(String::new());
    let scopes =
        computed(|| store::read_debug(|s| (s.revision, s.scopes.clone())).unwrap_or_default());
    pane()
        .child(
            row().h(px(29.)).child(heading("debugger.variables")).child(
                icon_menu(Lucide::EllipsisVertical, "debugger.options", 24.)
                    .child(option("debugger.hex", |d| &mut d.hex))
                    .child(option("debugger.types", |d| &mut d.types))
                    .child(option("debugger.parameters", |d| &mut d.parameter_types))
                    .child(option("debugger.modules", |d| &mut d.module_name))
                    .child(option("debugger.sources", |d| &mut d.source_name))
                    .child(option("debugger.mute", |d| &mut d.mute))
                    .child(menu_action(
                        || -> SharedString {
                            let check = if store::editor_pref(|p| p.inline_debug_values) {
                                "✓ "
                            } else {
                                "   "
                            };
                            format!("{check}{}", nsh_core::t!("debugger.inline_values")).into()
                        },
                        store::toggle_inline_debug_values,
                    )),
            ),
        )
        .child(
            row().px_2().child(
                text_field()
                    .min_w(px(0.))
                    .flex_1()
                    .test_id("debugger.variables_filter")
                    .placeholder(tr_string("debugger.filter_variables"))
                    .value(move || filter.get())
                    .on_change(move |v: &str| filter.set(v.into())),
            ),
        )
        .child(when(
            || store::variable_display().mute,
            || heading("debugger.muted"),
        ))
        .child(scroll().flex_1().min_h(px(0.)).child(dynamic(move || {
            let (revision, scopes) = scopes.get();
            let mut list = view().w_full().flex_col().px_1();
            if scopes.is_empty() {
                return list.child(heading("debugger.no_variables"));
            }
            for scope in scopes {
                let parent = scope.variables_reference;
                let open = signal(!scope.expensive);
                let toggle = move || {
                    if !open.get_untracked() && scope.expensive {
                        store::expand_variables(parent, revision);
                    }
                    open.set(!open.get_untracked());
                };
                list = list
                    .child(
                        row()
                            .rounded(px(4.))
                            .hover(|v| v.bg(|| theme().accent))
                            .child(disclosure(&scope.name, open, toggle))
                            .child(
                                button()
                                    .flex_1()
                                    .h(px(22.))
                                    .justify_start()
                                    .focus_visible(|v| {
                                        v.outline(px(2.)).outline_color(|| theme().ring)
                                    })
                                    .on_press(toggle)
                                    .child(
                                        text(scope.name)
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::SEMIBOLD),
                                    ),
                            ),
                    )
                    .child(when(
                        move || open.get(),
                        move || {
                            children_filtered(
                                parent,
                                revision,
                                1,
                                Some(filter),
                                RowKind::Variable,
                                String::new(),
                                None,
                            )
                        },
                    ));
            }
            list
        })))
}

fn watches() -> impl IntoElement {
    let expr = signal(String::new());
    let add = move || {
        let text = expr.get_untracked().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let mut items = store::watches();
        if !items.contains(&text) {
            items.push(text);
            store::update_watches(items);
        }
        expr.set(String::new());
    };
    let data = computed(|| {
        let (revision, values) =
            store::read_debug(|s| (s.revision, s.watches.clone())).unwrap_or_default();
        (revision, values, store::watches())
    });
    pane()
        .child(
            row().h(px(29.)).child(heading("debugger.watches")).child(
                icon_button(Lucide::Plus, tr("debugger.add_watch"), || false, add)
                    .test_id("debugger.add_watch"),
            ),
        )
        .child(
            row().px_2().child(
                text_field()
                    .min_w(px(0.))
                    .flex_1()
                    .test_id("debugger.expression")
                    .placeholder(tr_string("debugger.expression"))
                    .value(move || expr.get())
                    .on_change(move |v: &str| expr.set(v.into()))
                    .on_submit(move |_: &str| add()),
            ),
        )
        .child(scroll().flex_1().min_h(px(0.)).child(dynamic(move || {
            let (revision, values, items) = data.get();
            let mut list = view().w_full().flex_col().p_1();
            if items.is_empty() {
                return list.child(heading("debugger.no_watches"));
            }
            for name in items {
                let v = values
                    .iter()
                    .find(|v| v.name == name)
                    .cloned()
                    .unwrap_or(DebugVariable {
                        memory_reference: None,
                        name,
                        value: String::new(),
                        var_type: None,
                        variables_reference: 0,
                    });
                let path = v.name.clone();
                list = list.child(untracked(|| {
                    variable(v, 0, revision, 0, RowKind::Watch, path, None)
                }));
            }
            list
        })))
}

fn debug_console() -> impl IntoElement {
    let controls = console::Controls::new().prefix("debug");
    let lines = computed(store::debug_console_logs);
    pane()
        .flex_1()
        .child(
            row()
                .w_full()
                .h(px(30.))
                .px_1()
                .flex_shrink_0()
                .bg(|| theme().sidebar)
                .border_b_1()
                .border_color(|| theme().border)
                .child(console::toolbar(controls))
                .child(
                    icon_button(
                        Lucide::Eraser,
                        tr("console.clear"),
                        || false,
                        store::clear_debug_console,
                    )
                    .test_id("debugger.clear")
                    .disabled(move || lines.with(Vec::is_empty)),
                ),
        )
        .child(console::output(lines, controls))
}

pub fn debug_panel() -> impl IntoElement {
    let idle = computed(|| {
        matches!(store::debug_phase(), None | Some("stopped"))
            && !store::debug_active()
            && store::debug_sessions::selected().is_none()
            && store::debug_console_logs().is_empty()
            && store::debug_eval_input().is_empty()
    });
    dynamic(move || {
        if idle.get() {
            untracked(|| debug_intro().into_element())
        } else {
            untracked(|| session_panel().into_element())
        }
    })
}

fn debug_intro() -> impl IntoElement {
    let details = signal(false);
    let link = |id: &'static str| {
        button()
            .test_id(id)
            .min_w(px(0.))
            .items_start()
            .text_color(crate::theme::link)
            .focus_visible(|v| v.outline(px(2.)).outline_color(|| theme().ring))
    };
    let config = row()
        .flex_wrap()
        .child(
            text(tr("debugger.intro_launch"))
                .font_family("monospace")
                .text_size(px(13.))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            link("debugger.configure")
                .on_press(store::configurations::open)
                .child(
                    text(tr("debugger.intro_config"))
                        .font_family("monospace")
                        .text_size(px(13.))
                        .text_color(crate::theme::success),
                ),
        )
        .child(
            text(|| {
                let key = crate::controls::command_shortcut_label("run_config.edit");
                if key.is_empty() {
                    String::new()
                } else {
                    format!("({key})")
                }
            })
            .font_family("monospace")
            .text_size(px(13.))
            .text_color(|| theme().muted_foreground),
        );
    let help = link("debugger.guide")
        .expanded(move || Some(details.get()))
        .on_press(move || details.set(!details.get_untracked()))
        .child(
            text(tr("debugger.intro_help"))
                .text_color(crate::theme::success)
                .font_family("monospace")
                .text_size(px(13.)),
        );
    pane()
        .flex_1()
        .test_id("debugger.idle")
        .child(
            super::tool_header()
                .child(super::panel_title(store::BottomTab::Debug))
                .child(when(
                    || {
                        !store::plugin_debug_adapters().is_empty()
                            || !store::plugin_debug_locators().is_empty()
                    },
                    plugin_adapters_menu,
                ))
                .child(view().flex_1())
                .child(
                    icon_menu(Lucide::EllipsisVertical, "debugger.options", 24.)
                        .child(menu_action(
                            tr("run_config.edit"),
                            store::configurations::open,
                        ))
                        .child(menu_action(tr("debugger.view"), breakpoints::open)),
                )
                .child(super::hide_tool()),
        )
        .child(
            scroll().w_full().flex_1().min_h(px(0.)).child(
                view()
                    .w_full()
                    .min_h(relative(1.))
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .p_3()
                    .child(
                        view()
                            .flex_col()
                            .max_w(relative(1.))
                            .gap_1()
                            .text_color(|| theme().muted_foreground)
                            .child(
                                text(tr("debugger.intro"))
                                    .font_family("monospace")
                                    .text_size(px(13.)),
                            )
                            .child(config)
                            .child(view().h(px(10.)))
                            .child(help)
                            .child(when(
                                move || details.get(),
                                || {
                                    text(tr("debugger.guide_steps"))
                                        .test_id("debugger.steps")
                                        .font_family("monospace")
                                        .text_size(px(13.))
                                },
                            )),
                    ),
            ),
        )
}

fn session_panel() -> impl IntoElement {
    let console = signal(false);
    let session = computed(inspect::session);
    pane()
        .flex_1()
        .child(sessions::header())
        .child(toolbar(console))
        .child(when(
            || store::debug_phase() == Some("failed"),
            || {
                scroll().max_h(px(82.)).w_full().child(
                    view().selectable(true).w_full().px_2().py_1().child(
                        text(|| {
                            store::read_debug(|s| match &s.status {
                                Status::Error(e) => e.clone(),
                                _ => String::new(),
                            })
                            .unwrap_or_default()
                        })
                        .test_id("debugger.error")
                        .text_color(|| theme().destructive)
                        .text_size(px(12.))
                        .w_full(),
                    ),
                )
            },
        ))
        .child(inspect::choices())
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .style_when(move || console.get(), |s| s.hidden())
                .child(dynamic(move || {
                    let kind = session.get();
                    untracked(|| {
                        let split = h_resizable()
                            .handle_class(
                                "bg-border group-hover:bg-primary group-active:bg-primary",
                            )
                            .child(resizable_panel().min_size(px(112.)).child(frames()));
                        if let Some((_, native)) = kind {
                            split.child(
                                resizable_panel()
                                    .min_size(px(250.))
                                    .child(inspect::tools(native)),
                            )
                        } else {
                            split
                                .child(resizable_panel().min_size(px(162.)).child(variables()))
                                .child(resizable_panel().min_size(px(144.)).child(watches()))
                        }
                    })
                })),
        )
        .child(when(move || console.get(), debug_console))
}

#[cfg(test)]
mod display_tests {
    use super::*;
    #[test]
    fn display_options_do_not_mutate_variable_values_or_frame_locations() {
        let variable = DebugVariable {
            memory_reference: None,
            name: "n".into(),
            value: "42".into(),
            var_type: Some("int".into()),
            variables_reference: 0,
        };
        let options = Display {
            hex: true,
            types: false,
            parameter_types: false,
            module_name: true,
            source_name: false,
            ..Default::default()
        };
        assert_eq!(variable_label(&variable, options), "0x2a");
        assert_eq!(variable_label(&variable, Display::default()), "{int} 42");
        let frame = DebugStackFrame {
            id: 3,
            origin: open_deveco_core::FrameOrigin::Native,
            instruction_pointer: None,
            name: "read(int)".into(),
            file: Some("src/main.cpp".into()),
            line: 12,
            column: 1,
            module: Some("core".into()),
            can_restart: true,
        };
        assert_eq!(frame_label(&frame, options), "core!read():12");
        assert_eq!(
            frame_label(&frame, Display::default()),
            "read(int)  main.cpp:12"
        );
    }

    #[test]
    fn watch_editing_and_variable_filtering_follow_row_kind() {
        assert_eq!(
            double_click_action(RowKind::Watch, false),
            EditAction::WatchExpression
        );
        assert_eq!(
            double_click_action(RowKind::Variable, true),
            EditAction::VariableValue
        );
        assert_eq!(
            double_click_action(RowKind::Variable, false),
            EditAction::ToggleExpand
        );
        assert_eq!(
            double_click_action(RowKind::Eval, true),
            EditAction::ToggleExpand
        );
        let vars = [
            DebugVariable {
                memory_reference: None,
                name: "count".into(),
                value: "42".into(),
                var_type: Some("number".into()),
                variables_reference: 0,
            },
            DebugVariable {
                memory_reference: None,
                name: "user".into(),
                value: "Alice".into(),
                var_type: Some("string".into()),
                variables_reference: 0,
            },
        ];
        assert!(variable_matches(&vars[0], "cou"));
        assert!(variable_matches(&vars[1], "str"));
        assert!(vars.iter().all(|v| variable_matches(v, "")));
        assert!(!variable_matches(&vars[0], "user"));
    }

    #[test]
    fn inline_debug_values_match_identifiers_and_respect_mute_and_hex() {
        let source = "// count ignored\nconst count = 42;\nconst label = obj.count;\n";
        let vars = vec![
            DebugVariable {
                memory_reference: None,
                name: "count".into(),
                value: "42".into(),
                var_type: Some("int".into()),
                variables_reference: 0,
            },
            DebugVariable {
                memory_reference: None,
                name: "this".into(),
                value: "Page".into(),
                var_type: None,
                variables_reference: 1,
            },
        ];
        let items =
            store::compute_inline_debug_values(source, Some(2), &vars, Display::default(), None);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].line0, 1);
        assert_eq!(items[0].label, "count: 42");
        let hex = store::compute_inline_debug_values(
            source,
            Some(2),
            &vars,
            Display {
                hex: true,
                ..Default::default()
            },
            None,
        );
        assert_eq!(hex[0].label, "count: 0x2a");
        let muted = store::compute_inline_debug_values(
            source,
            Some(2),
            &vars,
            Display {
                mute: true,
                ..Default::default()
            },
            None,
        );
        assert!(muted.is_empty());
    }
}
