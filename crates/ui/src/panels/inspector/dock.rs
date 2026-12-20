//! Process selection and per-frame views for the Inspector tool window.
use super::*;
use open_deveco_core::{DeviceProcessInfo, StateBindingEntry};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tab {
    Attributes,
    Binding,
    Events,
}

fn bar() -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .h(px(35.))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .px_1()
        .bg(|| theme().sidebar)
        .border_b_1()
        .border_color(|| theme().border)
}

fn picker() -> impl IntoElement {
    let anchor = element_ref();
    let open = signal(false);
    let rows = signal(Vec::<DeviceProcessInfo>::new());
    let message = signal(SharedString::default());
    let source = signal(String::new());
    let toggle = move || {
        open.set(!open.get_untracked());
        if !open.get_untracked() {
            return;
        }
        let id = session::device();
        rows.set(Vec::new());
        source.set(id.clone());
        if id.is_empty() {
            message.set(tr("panels.profiler_no_device")());
            return;
        }
        message.set(tr("inspector.loading")());
        let service = app_services().device;
        let tools = store::current_toolchain();
        spawn(async move {
            let expected = id.clone();
            let result = blocking(move || {
                service.configure_toolchain(&tools);
                service.list_processes(&id)
            })
            .await;
            if source.get_untracked() != expected {
                return;
            }
            if session::device() != expected {
                open.set(false);
                return;
            }
            match result {
                Ok(Ok(processes)) => {
                    if processes.is_empty() {
                        message.set(tr("inspector.no_process")());
                    }
                    rows.set(processes);
                }
                Ok(Err(e)) => message.set(e.to_string().into()),
                Err(e) => message.set(e.to_string().into()),
            }
        });
    };
    view()
        .flex_1()
        .min_w(px(0.))
        .child(
            button()
                .test_id("inspector-process")
                .element_ref(&anchor)
                .flex_row()
                .items_center()
                .gap_1()
                .px_1()
                .h(px(28.))
                .rounded(px(4.))
                .hover(|s| s.bg(|| theme().accent))
                .on_press(toggle)
                .child(
                    text(|| -> SharedString {
                        inspector_state().with(|s| {
                            if let Some(name) = &s.offline {
                                return name.clone().into();
                            }
                            if let Some(p) = &s.process {
                                return format!("{} ({})", p.bundle_name, p.pid).into();
                            }
                            tr("inspector.process")()
                        })
                    })
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(|| theme().foreground),
                )
                .child(lucide_icon(Lucide::ChevronDown, 13., || {
                    color(theme().muted_foreground)
                })),
        )
        .child(when(
            move || open.get(),
            move || {
                overlay()
                    .anchor(&anchor)
                    .placement(Placement::Bottom)
                    .on_press_outside(move |_: &Point<Points>| open.set(false))
                    .on_cancel(move || open.set(false))
                    .child(
                        view()
                            .w(px(306.))
                            .max_h(px(295.))
                            .p_1()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(|| theme().border)
                            .bg(|| theme().popover)
                            .shadow_md()
                            .child(when(
                                move || rows.with(Vec::is_empty),
                                move || {
                                    text(move || message.get())
                                        .p_2()
                                        .text_size(px(12.))
                                        .text_color(|| theme().muted_foreground)
                                },
                            ))
                            .child(scroll().max_h(px(282.)).w_full().child(
                                view().flex_col().w_full().child(each(
                                    move || rows.get(),
                                    |p| p.pid,
                                    move |p, _| {
                                        let process = p.get_untracked();
                                        let label =
                                            format!("{}  ({})", process.bundle_name, process.pid);
                                        button()
                                            .h(px(26.))
                                            .w_full()
                                            .px_2()
                                            .hover(|s| s.bg(|| theme().accent))
                                            .on_press(move || {
                                                open.set(false);
                                                let id = session::device();
                                                if !id.is_empty() && id == source.get_untracked() {
                                                    session::select_process(process.clone(), id);
                                                }
                                            })
                                            .child(
                                                text(label)
                                                    .truncate()
                                                    .text_size(px(12.))
                                                    .text_color(|| theme().foreground),
                                            )
                                    },
                                )),
                            )),
                    )
            },
        ))
}

pub(super) fn center(compact: bool) -> impl IntoElement {
    let live = || inspector_state().with(|s| s.live);
    let three_d = || inspector_state().with(|s| s.three_d);
    view()
        .flex_col()
        .w_full()
        .h_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .overflow_hidden()
        .child(
            bar()
                .child(picker())
                .when(compact, |v| {
                    v.child(
                        primary_icon_button(
                            Lucide::RefreshCw,
                            tr("panels.inspector_capture"),
                            || session::start(false),
                        )
                        .disabled(inspector_busy),
                    )
                })
                .when(!compact, |v| {
                    v.child(
                        icon_button(
                            Lucide::RefreshCw,
                            tr("panels.inspector_capture"),
                            || false,
                            || session::start(false),
                        )
                        .disabled(inspector_busy),
                    )
                })
                .child(
                    button()
                        .test_id("inspector-live")
                        .h(px(25.))
                        .px_1p5()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .rounded(px(4.))
                        .hover(|s| s.bg(|| theme().accent))
                        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                        .cursor_pointer()
                        .tooltip(crate::controls::hint_tooltip(tr("inspector.live")))
                        .disabled(|| inspector_state().with(|s| s.process.is_none()))
                        .on_press(move || {
                            if live() {
                                session::stop()
                            } else {
                                session::start(true)
                            }
                        })
                        .child(lucide_icon(Lucide::Activity, 12., move || {
                            color(if live() {
                                crate::theme::success()
                            } else {
                                theme().muted_foreground
                            })
                        }))
                        .child(text(tr("inspector.live")).text_size(px(12.)).text_color(
                            move || {
                                if live() {
                                    crate::theme::success()
                                } else {
                                    theme().muted_foreground
                                }
                            },
                        )),
                )
                .child(icon_button(
                    Lucide::FileUp,
                    tr("inspector.load"),
                    || false,
                    session::pick,
                ))
                .child(
                    icon_button(
                        Lucide::FileDown,
                        tr("inspector.save"),
                        || false,
                        session::save,
                    )
                    .disabled(|| inspector_state().with(|s| s.snapshot.is_none())),
                )
                .child(
                    icon_button(Lucide::Layers, tr("inspector.layers"), three_d, || {
                        inspector_state().update(|s| {
                            s.three_d = !s.three_d;
                            session::update_options(s);
                        })
                    })
                    .test_id("inspector-3d")
                    .disabled(|| inspector_state().with(|s| s.snapshot.is_none())),
                ),
        )
        .child(when(three_d, depth::panel).otherwise(inspector_canvas))
}

pub(super) fn tree_header() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .flex_shrink_0()
        .child(
            bar()
                .child(
                    button()
                        .test_id("inspector-rs")
                        .flex_1()
                        .h(px(28.))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .px_1()
                        .hover(|s| s.bg(|| theme().accent))
                        .disabled(|| inspector_state().with(|s| s.snapshot.is_none()))
                        .on_press(|| inspector_state().update(|s| session::select_tree(s, !s.rs)))
                        .child(
                            text(|| {
                                if inspector_state().with(|s| s.rs) {
                                    tr("inspector.rs")()
                                } else {
                                    tr("inspector.tree")()
                                }
                            })
                            .text_size(px(12.))
                            .truncate()
                            .text_color(|| theme().foreground),
                        )
                        .child(lucide_icon(Lucide::ChevronDown, 13., || {
                            color(theme().muted_foreground)
                        })),
                )
                .child(icon_button(
                    Lucide::ChevronsUpDown,
                    tr("inspector.expand"),
                    || false,
                    || inspector_state().update(|s| s.collapsed.clear()),
                ))
                .child(icon_button(
                    Lucide::ChevronsDownUp,
                    tr("inspector.collapse"),
                    || false,
                    || {
                        inspector_state().update(|s| {
                            s.collapsed = (0..s.nodes.len())
                                .filter(|i| s.nodes[*i].depth == 0)
                                .collect()
                        })
                    },
                )),
        )
        .child(when(
            || inspector_state().with(|s| s.snapshot.is_some()),
            || {
                view().w_full().p_1().child(
                    text_field()
                        .w_full()
                        .value(inspector_filter)
                        .on_change(|v: &str| set_inspector_filter(v.to_owned()))
                        .placeholder(tr_string("panels.inspector_filter_placeholder")),
                )
            },
        ))
}

fn tab(tab: Tab, key: &'static str) -> impl IntoElement {
    let active = move || inspector_state().with(|s| s.tab == tab);
    button()
        .h_full()
        .min_w(px(0.))
        .px_1p5()
        .selected(active)
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .border_b_1()
        .border_color(move || {
            if active() {
                theme().ring
            } else {
                theme().sidebar
            }
        })
        .on_press(move || inspector_state().update(|s| s.tab = tab))
        .child(
            text(tr(key))
                .truncate()
                .text_size(px(12.))
                .text_color(move || {
                    if active() {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

pub(super) fn details() -> impl IntoElement {
    view()
        .w_full()
        .h_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .overflow_hidden()
        .child(
            bar()
                .child(tab(Tab::Attributes, "inspector.attrs"))
                .child(tab(Tab::Binding, "inspector.binding"))
                .child(tab(Tab::Events, "inspector.events")),
        )
        .child(when(
            || inspector_state().with(|s| s.tab == Tab::Attributes),
            inspector_props_pane,
        ))
        .child(when(
            || inspector_state().with(|s| s.tab == Tab::Binding),
            bindings,
        ))
        .child(when(
            || inspector_state().with(|s| s.tab == Tab::Events),
            events,
        ))
}

fn highlight(entry: &StateBindingEntry) {
    inspector_state().update(|s| {
        session::select_tree(s, false);
        s.filter.clear();
        s.highlighted = entry.component_ids.iter().cloned().collect();
        if s.highlighted.is_empty() {
            s.highlighted.insert(entry.owner_id.clone());
        }
        let matching = s
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| bound(s, node))
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        for i in matching.into_iter().rev() {
            select_node(s, i);
        }
    });
}

fn bindings() -> impl IntoElement {
    scroll().w_full().flex_1().min_h(px(0.)).child(dynamic(|| {
        let mut col = view().w_full().p_1().flex_col();
        let snapshot = inspector_state().with(|s| s.snapshot.clone());
        let entries = snapshot
            .as_ref()
            .map(|snap| snap.bindings.as_slice())
            .unwrap_or_default();
        if entries.is_empty() {
            return col
                .child(
                    text(tr("inspector.no_binding"))
                        .text_size(px(12.))
                        .p_2()
                        .text_color(|| theme().muted_foreground),
                )
                .into_element();
        }
        let selected = selected_inspector_node().map(|n| n.component_id.unwrap_or(n.id));
        let mut entries = entries.iter().collect::<Vec<_>>();
        entries.sort_by_key(|e| {
            !selected
                .as_ref()
                .is_some_and(|id| id == &e.owner_id || e.component_ids.contains(id))
        });
        for (i, e) in entries.into_iter().enumerate() {
            let entry = e.clone();
            let label = format!("{} {} = {}", e.decorator, e.name, e.value);
            let targets = format!("#{} → {}", e.owner_id, e.component_ids.join(", "));
            col = col.child(
                button()
                    .test_id(&format!("inspector-binding-{i}"))
                    .w_full()
                    .flex_col()
                    .p_2()
                    .gap_1()
                    .hover(|s| s.bg(|| theme().accent))
                    .on_press(move || highlight(&entry))
                    .child(
                        text(label)
                            .w_full()
                            .text_size(px(12.))
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        text(targets)
                            .w_full()
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground),
                    ),
            );
        }
        col.into_element()
    }))
}

fn events() -> impl IntoElement {
    let filter = signal("");
    let mut controls = bar()
        .child(
            icon_button(
                Lucide::Play,
                tr("inspector.record"),
                || inspector_state().with(|s| s.record),
                || {
                    inspector_state().update(|s| {
                        s.record = !s.record;
                        session::update_options(s);
                    })
                },
            )
            .disabled(|| inspector_state().with(|s| !s.live)),
        )
        .child(icon_button(
            Lucide::Trash,
            tr("inspector.clear"),
            || false,
            || {
                inspector_state().update(|s| {
                    if let Some(snapshot) = &mut s.snapshot {
                        Arc::make_mut(snapshot).events.clear();
                    }
                })
            },
        ));
    for (value, key) in [
        ("", "inspector.all"),
        ("touch", "inspector.touch"),
        ("mouse", "inspector.mouse"),
    ] {
        controls = controls.child(
            button()
                .px_2()
                .h(px(26.))
                .rounded(px(4.))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .on_press(move || filter.set(value))
                .child(text(tr(key)).text_size(px(12.)).text_color(move || {
                    if filter.get() == value {
                        theme().ring
                    } else {
                        theme().foreground
                    }
                })),
        );
    }
    view()
        .flex_col()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .child(controls)
        .child(
            text(tr("inspector.columns"))
                .p_1()
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        )
        .child(
            scroll()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(dynamic(move || {
                    let mut list = view().flex_col().w_full().p_1();
                    let snapshot = inspector_state().with(|s| s.snapshot.clone());
                    if let Some(frame) = snapshot {
                        for e in frame
                            .events
                            .iter()
                            .filter(|e| e.event_type.to_lowercase().contains(filter.get()))
                        {
                            list = list.child(
                                text(format!(
                                    "{}    {}    {}  {}",
                                    e.time, e.window_id, e.event_type, e.details
                                ))
                                .text_size(px(11.))
                                .text_color(|| theme().foreground),
                            );
                        }
                    }
                    list.into_element()
                })),
        )
}
