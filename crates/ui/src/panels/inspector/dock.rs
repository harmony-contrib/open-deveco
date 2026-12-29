//! Process selection and per-frame views for the Inspector tool window.
use super::*;
use crate::controls::{context_menu_action, with_context_menu};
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
    let generation = signal(0_u64);
    let toggle = move || {
        let request = generation.get_untracked().wrapping_add(1);
        generation.set(request);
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
            if !open.get_untracked()
                || generation.get_untracked() != request
                || source.get_untracked() != expected
            {
                return;
            }
            if session::device() != expected {
                open.set(false);
                return;
            }
            match result {
                Ok(Ok(processes)) => {
                    message.set(tr("inspector.no_process")());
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
                .w_full()
                .min_w(px(0.))
                .max_w(px(270.))
                .overflow_hidden()
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .expanded(move || open.get())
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
                    .flex_1()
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
                let query = signal(String::new());
                let matches = computed(move || {
                    let query = query.get().trim().to_lowercase();
                    rows.with(|all| {
                        all.iter()
                            .filter(|p| {
                                query.is_empty()
                                    || p.bundle_name.to_lowercase().contains(&query)
                                    || p.pid.to_string().contains(&query)
                            })
                            .cloned()
                            .collect::<Vec<_>>()
                    })
                });
                let index = crate::controls::popup_selection(move || matches.with(Vec::len));
                let dismiss = move || {
                    open.set(false);
                    anchor.focus();
                };
                let choose = move |rank: usize| {
                    let Some(process) = matches.with(|items| items.get(rank).cloned()) else {
                        return;
                    };
                    let id = session::device();
                    let valid = !id.is_empty() && id == source.get_untracked();
                    dismiss();
                    if valid {
                        session::select_process(process, id);
                    }
                };
                overlay()
                    .anchor(&anchor)
                    .placement(Placement::Bottom)
                    .on_press_outside(move |_: &Point<Points>| open.set(false))
                    .on_cancel(dismiss)
                    .child(
                        view()
                            .w(px(306.))
                            .max_h(px(295.))
                            .p_1()
                            .flex_col()
                            .gap_1()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(|| theme().border)
                            .bg(|| theme().popover)
                            .shadow_md()
                            .child(
                                text_field()
                                    .test_id("inspector.process-search")
                                    .label(tr("inspector.search_process"))
                                    .placeholder(tr_string("inspector.search_process"))
                                    .w_full()
                                    .auto_focus(true)
                                    .value(move || query.get())
                                    .on_change(move |value: &str| {
                                        index.set(0);
                                        query.set(value.to_owned());
                                    })
                                    .on_submit(move |_: &str| choose(index.get_untracked())),
                            )
                            .child(when(
                                move || matches.with(Vec::is_empty),
                                move || {
                                    text(move || message.get())
                                        .p_2()
                                        .text_size(px(12.))
                                        .text_color(|| theme().muted_foreground)
                                },
                            ))
                            .child(scroll().max_h(px(246.)).w_full().child(
                                view().flex_col().w_full().child(each(
                                    move || matches.get(),
                                    |p| (p.pid, p.bundle_name.clone()),
                                    move |p, rank| {
                                        let process = p.get_untracked();
                                        let label =
                                            format!("{}  ({})", process.bundle_name, process.pid);
                                        let active = move || index.get() == rank.get();
                                        let row = element_ref();
                                        effect(move || {
                                            if active() {
                                                row.reveal(Default::default());
                                            }
                                        });
                                        button()
                                            .test_id(&format!("inspector.process-{}", process.pid))
                                            .element_ref(&row)
                                            .selected(active)
                                            .h(px(26.))
                                            .w_full()
                                            .min_w(px(0.))
                                            .px_2()
                                            .hover(|s| s.bg(|| theme().accent))
                                            .style_when(active, |s| s.bg(|| theme().accent))
                                            .on_press(move || choose(rank.get()))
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

fn window_picker() -> impl IntoElement {
    let windows = computed(|| {
        inspector_state().with(|s| {
            s.snapshot
                .as_ref()
                .filter(|snapshot| {
                    s.process.is_some() && s.offline.is_none() && snapshot.windows.len() > 1
                })
                .map(|snapshot| snapshot.windows.clone())
                .unwrap_or_default()
        })
    });
    dynamic(move || {
        let list = windows.get();
        if list.is_empty() {
            return view().into_element();
        }
        let mut items = vec![
            crate::controls::menu_action(tr("inspector.focused_window"), || {
                session::select_window(None)
            })
            .into_element(),
        ];
        items.extend(list.into_iter().map(|(id, name)| {
            crate::controls::menu_action(SharedString::from(format!("{name} ({id})")), move || {
                session::select_window(Some(id))
            })
            .into_element()
        }));
        crate::controls::config_menu(
            Lucide::LayoutGrid,
            || {
                inspector_state().with(|s| {
                    let id = s.window_id.or_else(|| s.snapshot.as_ref()?.window_id);
                    s.snapshot
                        .as_ref()
                        .and_then(|f| f.windows.iter().find(|(w, _)| Some(*w) == id))
                        .map(|(w, name)| format!("{name} ({w})").into())
                        .unwrap_or_else(tr("inspector.focused_window"))
                })
            },
            || px(132.),
            items,
        )
        .into_element()
    })
}

pub(super) fn center(compact: bool) -> impl IntoElement {
    let live = || inspector_state().with(|s| s.live);
    let three_d = || inspector_state().with(|s| s.three_d && s.snapshot.is_some());
    let wide = signal(compact);
    view()
        .flex_col()
        .w_full()
        .h_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .overflow_hidden()
        .child(
            bar()
                .on_layout(move |b: &Bounds<Points>| wide.set(compact && b.size.width.0 >= 440.))
                .child(picker())
                .child(window_picker())
                .child(
                    when(
                        move || wide.get(),
                        || {
                            primary_icon_button(
                                Lucide::RefreshCw,
                                tr("panels.inspector_capture"),
                                || session::start(false),
                            )
                            .disabled(inspector_busy)
                        },
                    )
                    .otherwise(|| {
                        icon_button(
                            Lucide::RefreshCw,
                            tr("panels.inspector_capture"),
                            || false,
                            || session::start(false),
                        )
                        .disabled(inspector_busy)
                    }),
                )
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
                        .min_w(px(0.))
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
                .child(
                    icon_button(
                        Lucide::ChevronsUpDown,
                        tr("inspector.expand"),
                        || false,
                        || inspector_state().update(|s| s.collapsed.clear()),
                    )
                    .test_id("inspector.expand")
                    .disabled(|| !can_fold_tree()),
                )
                .child(
                    icon_button(
                        Lucide::ChevronsDownUp,
                        tr("inspector.collapse"),
                        || false,
                        || {
                            inspector_state().update(|s| {
                                s.collapsed = s
                                    .nodes
                                    .windows(2)
                                    .enumerate()
                                    .filter_map(|(i, p)| (p[1].depth > p[0].depth).then_some(i))
                                    .collect()
                            })
                        },
                    )
                    .test_id("inspector.collapse")
                    .disabled(|| !can_fold_tree()),
                ),
        )
        .child(when(
            || inspector_state().with(|s| s.snapshot.is_some()),
            || {
                view().w_full().p_1().child(
                    text_field()
                        .test_id("inspector.filter")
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
        .test_id(key)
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
            let location = binding_location_hint(&entry);
            let activate_entry = entry.clone();
            let menu_entry = entry.clone();
            let mut row = button()
                .test_id(&format!("inspector-binding-{i}"))
                .w_full()
                .flex_col()
                .p_2()
                .gap_1()
                .hover(|s| s.bg(|| theme().accent))
                .on_press(move || {
                    highlight(&activate_entry);
                    if !jump_binding_source(&activate_entry) {
                        store::set_status_custom(tr("inspector.binding_missing")().to_string());
                    }
                })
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
                );
            if let Some(location) = location {
                row = row.child(
                    text(format!("{} {location}", tr("inspector.binding_location")()))
                        .test_id(&format!("inspector-binding-location-{i}"))
                        .w_full()
                        .truncate()
                        .text_size(px(10.5))
                        .text_color(|| theme().ring),
                );
            }
            col = col.child(with_context_menu(
                row,
                [context_menu_action(
                    Some(Lucide::FileCode),
                    tr("inspector.jump_declaration"),
                    None,
                    || false,
                    move || {
                        highlight(&menu_entry);
                        if !jump_binding_source(&menu_entry) {
                            store::set_status_custom(tr("inspector.binding_missing")().to_string());
                        }
                    },
                )
                .into_element()],
            ));
        }
        col.into_element()
    }))
}

fn event_cells(time: SharedString, window: SharedString, kind: SharedString, header: bool) -> View {
    let cell = move |label: SharedString, width: f32| {
        text(label)
            .min_w(px(width))
            .whitespace_nowrap()
            .font_family("monospace")
            .text_size(px(11.))
            .text_color(move || {
                if header {
                    theme().muted_foreground
                } else {
                    theme().foreground
                }
            })
    };
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .px_1()
        .py_0p5()
        .child(cell(time, 120.).w(px(120.)).truncate())
        .child(cell(window, 104.).w(px(104.)).truncate())
        .child(cell(kind, 120.))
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
    controls = controls.child(
        text(tr("inspector.event_filter"))
            .text_size(px(11.))
            .text_color(|| theme().muted_foreground),
    );
    for (value, key) in [
        ("", "inspector.all"),
        ("touch", "inspector.touch"),
        ("mouse", "inspector.mouse"),
    ] {
        controls = controls.child(
            button()
                .test_id(key)
                .selected(move || filter.get() == value)
                .px_1()
                .h(px(26.))
                .rounded(px(4.))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .on_press(move || filter.set(value))
                .flex_row()
                .items_center()
                .gap_1()
                .child(lucide_icon(
                    move || {
                        if filter.get() == value {
                            Lucide::SquareCheck
                        } else {
                            Lucide::Square
                        }
                    },
                    12.,
                    || color(theme().muted_foreground),
                ))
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
        .child(
            scroll()
                .horizontal()
                .w_full()
                .h(px(35.))
                .flex_shrink_0()
                .child(controls),
        )
        .child(
            scroll().horizontal().w_full().min_h(px(0.)).flex_1().child(
                view()
                    .h_full()
                    .flex_col()
                    .child(event_cells(
                        tr("inspector.event_time")(),
                        tr("inspector.event_window")(),
                        tr("inspector.event_type")(),
                        true,
                    ))
                    .child(scroll().flex_1().min_h(px(0.)).child(dynamic(move || {
                        let mut list = view().flex_col();
                        let snapshot = inspector_state().with(|s| s.snapshot.clone());
                        if let Some(frame) = snapshot {
                            for e in frame
                                .events
                                .iter()
                                .filter(|e| e.event_type.to_lowercase().contains(filter.get()))
                            {
                                list = list.child(event_cells(
                                    e.time.clone().into(),
                                    e.window_id.clone().into(),
                                    format!("{}  {}", e.event_type, e.details).into(),
                                    false,
                                ));
                            }
                        }
                        list
                    }))),
            ),
        )
}
