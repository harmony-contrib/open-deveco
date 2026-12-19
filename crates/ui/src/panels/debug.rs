//! Debug tool window. Adapter references are only valid for one pause.
mod inspect;
use crate::{
    controls::{
        icon_button, lucide_icon, menu_action, popup_menu, secondary_button, text_field,
        with_context_menu,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    store,
    windows::breakpoints,
};
use nsh_base::{button, h_resizable, resizable_panel, theme};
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
    icon_button(icon, tr(key), || false, run).disabled(move || !enabled())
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

fn toolbar(console: Signal<bool>) -> impl IntoElement {
    super::panel_toolbar()
        .child(super::panel_title(store::BottomTab::Debug))
        .child(engines())
        .child(
            row()
                .flex_1()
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
                .child(command(
                    Lucide::ArrowDown,
                    "debugger.smart",
                    paused,
                    store::smart_step,
                ))
                .child(command(
                    Lucide::ArrowUpFromLine,
                    "panels.debug_step_out",
                    paused,
                    store::debug_step_out,
                ))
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
                        .justify_center()
                        .rounded(px(4.))
                        .style_when(move || !console.get(), |v| v.bg(|| theme().accent))
                        .child(text(tr("debugger.debugger")).text_size(px(12.))),
                )
                .child(
                    button()
                        .on_press(move || console.set(true))
                        .px_2()
                        .h(px(25.))
                        .justify_center()
                        .rounded(px(4.))
                        .style_when(move || console.get(), |v| v.bg(|| theme().accent))
                        .child(text(tr("debugger.console")).text_size(px(12.))),
                )
                .child(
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
                    .min_w(px(0.))
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground),
                ),
        )
        .child(
            row()
                .child(
                    text_field()
                        .w(px(158.))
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
                ),
        )
        .child(super::hide_tool())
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
            let mut list = view().w_full().p_1().flex_col();
            for f in frames {
                let file = f
                    .file
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .unwrap_or_default()
                    .to_string_lossy();
                use open_deveco_core::FrameOrigin;
                let engine = match f.origin {
                    FrameOrigin::ArkTs => "ArkTS".into(),
                    FrameOrigin::Native => "Native".into(),
                    FrameOrigin::Async => nsh_core::t!("debugger.async_frame"),
                    FrameOrigin::Adapter => "DAP".into(),
                };
                let label = if !file.is_empty() && f.line > 0 {
                    format!("[{engine}] {}  {file}:{}", f.name, f.line)
                } else if let Some(pc) = &f.instruction_pointer {
                    format!("[{engine}] {}  {pc}", f.name)
                } else {
                    format!("[{engine}] {}", f.name)
                };
                list = list.child(
                    button()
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
                        .child(text(label).truncate().text_size(px(12.))),
                );
            }
            list
        })))
}

fn disclosure(open: Signal<bool>, toggle: impl Fn() + 'static) -> impl IntoElement {
    button()
        .on_press(toggle)
        .w(px(16.))
        .h(px(20.))
        .justify_center()
        .items_center()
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

fn children(parent: i64, revision: u64, depth: usize) -> AnyElement {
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
            for var in vars {
                list = list.child(variable(var, parent, revision, depth));
            }
        }
        list
    })
    .into_element()
}

fn variable(var: DebugVariable, parent: i64, revision: u64, depth: usize) -> AnyElement {
    let open = signal(false);
    let editing = signal(false);
    let writable = parent > 0 && !store::read_debug(|s| s.offline).unwrap_or_default();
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
    let mut line = row()
        .w_full()
        .pl(px(6. + 14. * depth as f32))
        .h(px(23.))
        .hover(|v| v.bg(|| theme().accent));
    if child > 0 {
        line = line.child(disclosure(open, toggle));
    } else {
        line = line.child(view().w(px(16.)));
    }
    let value = var.value.clone();
    let label = var.name.clone();
    let display = button()
        .flex_1()
        .min_w(px(0.))
        .h_full()
        .flex_row()
        .items_center()
        .gap_1()
        .on_press(move || {
            let now = Instant::now();
            if writable
                && previous
                    .replace(Some(now))
                    .is_some_and(|t| now.duration_since(t) < Duration::from_millis(450))
            {
                previous.set(None);
                editing.set(true);
            } else if parent == 0 {
                toggle()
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
            .text_color(|| theme().primary),
        );
    if writable {
        let mut items =
            vec![menu_action(tr("debugger.set_value"), move || editing.set(true)).into_element()];
        inspect::watch_items(&mut items, &name, parent, revision);
        line = line.child(with_context_menu(display, items));
    } else if parent > 0 {
        line = line.child(display);
    } else {
        line = line.child(display).child(icon_button(
            Lucide::Minus,
            tr("debugger.remove"),
            || false,
            move || {
                let mut items = store::watches();
                items.retain(|v| v != &name);
                store::update_watches(items)
            },
        ));
    }
    view()
        .flex_col()
        .w_full()
        .child(line)
        .child(when(
            move || editing.get(),
            move || {
                let key = key.clone();
                let original = var.value.clone();
                let input = signal(original);
                let commit = move || {
                    let value = input.get_untracked();
                    if !value.is_empty() {
                        store::set_variable(parent, revision, key.clone(), value);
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
            move || children(child, revision, depth + 1),
        ))
        .into_element()
}

fn variables() -> impl IntoElement {
    let scopes =
        computed(|| store::read_debug(|s| (s.revision, s.scopes.clone())).unwrap_or_default());
    pane()
        .child(row().h(px(29.)).child(heading("debugger.variables")))
        .child(scroll().flex_1().min_h(px(0.)).child(dynamic(move || {
            let (revision, scopes) = scopes.get();
            let mut list = view().w_full().flex_col().px_1();
            for scope in scopes {
                let parent = scope.variables_reference;
                let open = signal(!scope.expensive);
                let toggle = move || open.set(!open.get_untracked());
                list = list
                    .child(
                        row().child(disclosure(open, toggle)).child(
                            button().on_press(toggle).child(
                                text(scope.name)
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD),
                            ),
                        ),
                    )
                    .child(when(
                        move || open.get(),
                        move || children(parent, revision, 1),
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
                        name,
                        value: String::new(),
                        var_type: None,
                        variables_reference: 0,
                    });
                list = list.child(variable(v, 0, revision, 0));
            }
            list
        })))
}

pub fn debug_panel() -> impl IntoElement {
    let console = signal(false);
    pane()
        .flex_1()
        .child(toolbar(console))
        .child(inspect::choices())
        .child(when(
            move || !console.get() && inspect::native(),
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
            move || !console.get() && !inspect::native(),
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
        .child(when(
            move || console.get(),
            || {
                scroll().flex_1().w_full().min_h(px(0.)).child(
                    view().w_full().p_2().flex_col().gap_0p5().child(each(
                        || {
                            store::debug_console_logs()
                                .into_iter()
                                .enumerate()
                                .collect::<Vec<_>>()
                        },
                        |(idx, _)| *idx,
                        |item, _| {
                            text(move || item.get().1)
                                .text_size(px(12.))
                                .line_height(LineHeight::Normal)
                                .text_color(|| theme().foreground)
                        },
                    )),
                )
            },
        ))
}
