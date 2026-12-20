//! Debug tool window. Adapter references are only valid for one pause.
mod inspect;
use super::console;
use crate::{
    controls::{
        button, command_button, icon_button, icon_menu, lucide_icon, menu_action, popup_menu,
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
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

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
            row().children(
                [
                    (false, nsh_core::t!("attach.arkts")),
                    (true, nsh_core::t!("attach.native")),
                ]
                .map(|(native, label)| {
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
                }),
            )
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
            Some(Status::Error(e)) => e,
        }
        .into()
    })
    .truncate()
    .test_id("debugger.status")
    .max_w(px(160.))
    .text_size(px(11.5))
    .text_color(|| theme().muted_foreground)
}

fn evaluate(console: Signal<bool>, compact: bool) -> View {
    row()
        .test_id("debugger.evaluate")
        .flex_shrink_0()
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
        .child(when(
            || store::read_debug(|s| s.capabilities.restart_frame).unwrap_or(false),
            || {
                command(
                    Lucide::RotateCcw,
                    "debugger.restart",
                    store::can_restart,
                    store::restart_current,
                )
            },
        ))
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
            move || evaluate(console, true).w_full().px_2p5().pb_1(),
        ))
}

use open_deveco_core::{DebugStackFrame, VariableDisplayOptions as Display};
fn option(key: &'static str, field: fn(&mut Display) -> &mut bool) -> impl IntoElement {
    menu_action(
        move || -> SharedString {
            let mut options = store::variable_display();
            let check = if *field(&mut options) { "✓ " } else { "   " };
            format!("{check}{}", nsh_core::t!(key)).into()
        },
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
fn variable_label(var: &DebugVariable, d: Display) -> String {
    let mut value = var.value.clone();
    if d.hex
        && !matches!(
            var.var_type.as_deref(),
            Some("string" | "String" | "std::string")
        )
        && let Ok(n) = value.parse::<i128>()
    {
        value = format!("{}0x{:x}", if n < 0 { "-" } else { "" }, n.unsigned_abs());
    }
    if d.types
        && let Some(ty) = &var.var_type
    {
        value = format!("{{{ty}}} {value}");
    }
    value
}

fn frames() -> impl IntoElement {
    let threads = computed(|| store::read_debug(|s| s.threads.clone()).unwrap_or_default());
    let stack = computed(|| {
        store::read_debug(|s| (s.selected_frame_id, s.frames.clone())).unwrap_or_default()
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
                ),
        )
        .child(scroll().flex_1().min_h(px(0.)).child(dynamic(move || {
            let (selected, frames) = stack.get();
            let nav_frames = frames.clone();
            let mut list =
                view()
                    .w_full()
                    .p_1()
                    .flex_col()
                    .on_key_down(move |e: &nsh_core::KeyEvent| {
                        if nav_frames.is_empty() {
                            return;
                        }
                        let delta = match e.key.as_ref() {
                            "ArrowDown" => 1isize,
                            "ArrowUp" => -1isize,
                            _ => return,
                        };
                        let current = selected
                            .and_then(|id| nav_frames.iter().position(|f| f.id == id))
                            .unwrap_or(0) as isize;
                        let next =
                            (current + delta).clamp(0, nav_frames.len() as isize - 1) as usize;
                        let f = &nav_frames[next];
                        if f.origin == open_deveco_core::FrameOrigin::Async {
                            if let Some(path) = f.file.clone() {
                                store::open_diagnostic_location(path, f.line, f.column);
                            }
                        } else {
                            store::debug_select_frame(f.id, f.file.clone(), f.line, f.column);
                        }
                    });
            for f in frames {
                use open_deveco_core::FrameOrigin;
                let engine = match f.origin {
                    FrameOrigin::ArkTs => "ArkTS".into(),
                    FrameOrigin::Native => "Native".into(),
                    FrameOrigin::Async => nsh_core::t!("debugger.async_frame"),
                    FrameOrigin::Adapter => "DAP".into(),
                };
                let label = if f.line > 0 {
                    format!("[{engine}] {}", frame_label(&f, store::variable_display()))
                } else if let Some(pc) = &f.instruction_pointer {
                    format!("[{engine}] {}  {pc}", f.name)
                } else {
                    format!("[{engine}] {}", f.name)
                };
                let b = button()
                    .w_full()
                    .px_2()
                    .h(px(23.))
                    .justify_center()
                    .rounded(px(4.))
                    .hover(|v| v.bg(|| theme().accent))
                    .style_when(selected == Some(f.id), |v| v.bg(|| theme().accent))
                    .on_press(move || {
                        if f.origin == FrameOrigin::Async {
                            if let Some(path) = f.file.clone() {
                                store::open_diagnostic_location(path, f.line, f.column);
                            }
                        } else {
                            store::debug_select_frame(f.id, f.file.clone(), f.line, f.column)
                        }
                    })
                    .child(text(label).truncate().text_size(px(12.)));
                let mut menu = Vec::new();
                if store::read_debug(|s| s.capabilities.restart_frame).unwrap_or(false) {
                    menu.push(
                        menu_action(tr("debugger.restart"), move || store::restart_frame(f.id))
                            .disabled(!f.can_restart || f.id < 0 || f.origin == FrameOrigin::Async)
                            .into_element(),
                    );
                }
                menu.push(menu_action(tr("debugger.cursor"), store::run_to_cursor).into_element());
                menu.push(
                    menu_action(tr("debugger.force_cursor"), store::force_to_cursor).into_element(),
                );
                list = list.child(with_context_menu(b, menu));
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

pub(crate) fn filter_variables(vars: &[DebugVariable], query: &str) -> Vec<DebugVariable> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return vars.to_vec();
    }
    vars.iter()
        .filter(|v| {
            v.name.to_ascii_lowercase().contains(&q)
                || v.value.to_ascii_lowercase().contains(&q)
                || v.var_type
                    .as_deref()
                    .is_some_and(|t| t.to_ascii_lowercase().contains(&q))
        })
        .cloned()
        .collect()
}

pub(crate) fn variable_tree_row(var: DebugVariable, revision: u64, depth: usize) -> AnyElement {
    variable(var, 0, revision, depth, RowKind::Eval)
}

fn children(parent: i64, revision: u64, depth: usize) -> AnyElement {
    children_filtered(parent, revision, depth, String::new(), RowKind::Variable)
}

fn children_filtered(
    parent: i64,
    revision: u64,
    depth: usize,
    filter: String,
    kind: RowKind,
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
    dynamic(move || {
        let mut list = view().w_full().flex_col();
        if let Some(vars) = data.get() {
            let shown = if depth == 1 && !filter.trim().is_empty() {
                filter_variables(&vars, &filter)
            } else {
                vars
            };
            for var in shown {
                list = list.child(variable(var, parent, revision, depth, kind));
            }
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
) -> AnyElement {
    let open = signal(false);
    let editing = signal(false);
    let offline = store::read_debug(|s| s.offline).unwrap_or_default();
    let writable_value = kind == RowKind::Variable && parent > 0 && !offline;
    let editable_watch = kind == RowKind::Watch;
    let action_on_dblclick = double_click_action(kind, writable_value);
    let name = var.name.clone();
    let key = name.clone();
    let previous = Cell::new(None::<Instant>);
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
    let child_kind = match kind {
        RowKind::Eval => RowKind::Eval,
        RowKind::Watch | RowKind::Variable => RowKind::Variable,
    };
    let mut line = row()
        .w_full()
        .pl(px(6. + 14. * depth as f32))
        .h(px(23.))
        .hover(|v| v.bg(|| theme().accent))
        .on_key_down(move |e: &nsh_core::KeyEvent| match e.key.as_ref() {
            "ArrowRight" if child > 0 && !open.get_untracked() => {
                store::expand_variables(child, revision);
                open.set(true);
            }
            "ArrowLeft" if child > 0 && open.get_untracked() => {
                open.set(false);
            }
            "Enter" if editable_watch || writable_value => {
                editing.set(true);
            }
            "Enter" if child > 0 => toggle(),
            _ => {}
        });
    if child > 0 {
        line = line.child(disclosure(&var.name, open, toggle));
    } else {
        line = line.child(view().w(px(16.)));
    }
    let value = variable_label(&var, store::variable_display());
    let label = var.name.clone();
    let display = button()
        .flex_1()
        .min_w(px(0.))
        .h_full()
        .flex_row()
        .items_center()
        .gap_1()
        .focus_visible(|v| v.outline(px(2.)).outline_color(|| theme().ring))
        .on_press(move || {
            let now = Instant::now();
            let is_double = previous
                .replace(Some(now))
                .is_some_and(|t| now.duration_since(t) < Duration::from_millis(450));
            if is_double {
                previous.set(None);
                match action_on_dblclick {
                    EditAction::WatchExpression | EditAction::VariableValue => {
                        editing.set(true);
                    }
                    EditAction::ToggleExpand => toggle(),
                }
            } else if child > 0 {
                toggle();
            }
        })
        .child(
            text(label)
                .truncate()
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
        .child(
            text(if value.is_empty() {
                String::new()
            } else {
                format!("= {value}")
            })
            .min_w(px(0.))
            .truncate()
            .text_size(px(12.))
            .text_color(crate::theme::link),
        );
    let copy_name = name.clone();
    let copy = menu_action(tr("debugger.copy_json"), move || {
        store::copy_variable(parent, copy_name.clone(), revision)
    })
    .into_element();
    let mut menu = vec![copy];
    if kind != RowKind::Watch {
        let watch_expr = name.clone();
        menu.insert(
            0,
            menu_action(tr("debugger.add_watch"), move || {
                store::add_watch(watch_expr.clone())
            })
            .into_element(),
        );
    }
    inspect::memory_item(&mut menu, &var, revision);
    if writable_value {
        let mut items =
            vec![menu_action(tr("debugger.set_value"), move || editing.set(true)).into_element()];
        items.extend(menu);
        inspect::watch_items(&mut items, &name, parent, revision);
        line = line.child(with_context_menu(display, items));
    } else if editable_watch {
        let mut items =
            vec![menu_action(tr("debugger.edit_watch"), move || editing.set(true)).into_element()];
        items.extend(menu);
        let remove_name = name.clone();
        line = line
            .child(with_context_menu(display, items))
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
                let commit = move || {
                    let value = input.get_untracked();
                    if !value.trim().is_empty() {
                        if editable_watch {
                            store::rename_watch(&key, value);
                        } else {
                            store::set_variable(parent, revision, key.clone(), value);
                        }
                        editing.set(false);
                    }
                };
                let submit = commit.clone();
                row()
                    .px_2()
                    .child(
                        text_field()
                            .flex_1()
                            .min_w(px(0.))
                            .auto_focus(true)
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
                        move || editing.set(false),
                    ))
            },
        ))
        .child(when(
            move || open.get(),
            move || children_filtered(child, revision, depth + 1, String::new(), child_kind),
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
            let query = filter.get();
            let mut list = view().w_full().flex_col().px_1();
            for scope in scopes {
                let parent = scope.variables_reference;
                let open = signal(!scope.expensive);
                let toggle = move || open.set(!open.get_untracked());
                let scope_filter = query.clone();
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
                                scope_filter.clone(),
                                RowKind::Variable,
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
                list = list.child(variable(v, 0, revision, 0, RowKind::Watch));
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
    let console = signal(false);
    pane()
        .flex_1()
        .child(toolbar(console))
        .child(inspect::choices())
        .child(when(
            move || !console.get() && inspect::has_tools(),
            || {
                view().flex_1().w_full().min_h(px(0.)).child(
                    h_resizable()
                        .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                        .child(resizable_panel().min_size(px(132.)).child(frames()))
                        .child(resizable_panel().min_size(px(330.)).child(inspect::tools())),
                )
            },
        ))
        .child(when(
            move || !console.get() && !inspect::has_tools(),
            || {
                view().flex_1().w_full().min_h(px(0.)).child(
                    h_resizable()
                        .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                        .child(resizable_panel().min_size(px(132.)).child(frames()))
                        .child(resizable_panel().min_size(px(162.)).child(variables()))
                        .child(resizable_panel().min_size(px(144.)).child(watches())),
                )
            },
        ))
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
        let vars = vec![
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
        assert_eq!(filter_variables(&vars, "COU").len(), 1);
        assert_eq!(filter_variables(&vars, "str")[0].name, "user");
        assert_eq!(filter_variables(&vars, "").len(), 2);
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
