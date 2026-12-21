use super::*;
use crate::controls::{
    button, item_background, lucide_icon, popup, popup_key, popup_selection, primary_button,
    secondary_button,
};
use hilog::Process;
use open_deveco_core::hilog::{HiLogOptions, HiLogType, MAX_CAPACITY, MIN_CAPACITY};

fn label(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(12.))
        .text_color(|| theme().muted_foreground)
}
fn col() -> View {
    view().flex_col().w_full().min_w(px(0.)).gap_1()
}
fn row() -> View {
    view().flex_row().items_center().w_full().gap_1()
}
fn menu(
    id: &'static str,
    icon: Lucide,
    title: impl Fn() -> SharedString + Copy + 'static,
    process: bool,
    body: impl Fn(Signal<bool>) -> View + Copy + 'static,
) -> impl IntoElement {
    let open = signal(false);
    let trigger = element_ref();
    let mut target = view()
        .test_id(id)
        .element_ref(&trigger)
        .accessible(true)
        .label(title)
        .focusable(true)
        .cursor_pointer()
        .h(px(26.))
        .px_1()
        .gap_1()
        .flex_row()
        .items_center()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(lucide_icon(icon, 15., || color(theme().foreground)));
    if process {
        target = target
            .w(px(198.))
            .border_1()
            .border_color(|| theme().border)
            .child(
                text(title)
                    .text_size(px(12.))
                    .min_w(px(0.))
                    .flex_1()
                    .truncate(),
            )
            .child(lucide_icon(Lucide::ChevronDown, 12., || {
                color(theme().muted_foreground)
            }));
    } else {
        target = target
            .tooltip(crate::controls::hint_tooltip(title))
            .w(px(25.))
            .justify_center();
    }
    popup(Placement::Top)
        .align(Align::Start)
        .open(move || Some(open.get()))
        .on_open_change(move |event: &nsh_base::PopoverEvent| {
            if let nsh_base::PopoverEvent::OpenChange(show, _) = event {
                open.set(*show);
                if *show {
                    trigger.focus();
                }
            }
        })
        .trigger(target)
        .child(when(
            move || open.get(),
            move || {
                popup_key("escape", move || {
                    open.set(false);
                    trigger.focus();
                });
                body(open)
            },
        ))
}
fn process_name(p: &Process, historical: bool) -> SharedString {
    match p {
        Process::All => tr("hilog_sessions.all")(),
        Process::Current(bundle) => format!("{} · {bundle}", tr("device_tools.current")()).into(),
        Process::Package(bundle) => bundle.clone().into(),
        Process::Pid(pid, name) => {
            if historical {
                format!("{name} [{pid}] · {}", tr("hilog_sessions.exited")()).into()
            } else {
                format!("{name} [{pid}]").into()
            }
        }
    }
}

pub(super) fn processes() -> impl IntoElement {
    menu(
        "hilog.process",
        Lucide::UserRound,
        || hilog::with(|t| process_name(&t.filters.process, false)),
        true,
        |open| {
            untracked(hilog::refresh_processes);
            let query = signal(String::new());
            let loaded = computed(|| hilog::with(|t| t.resolving));
            let choices = computed(move || {
                loaded.get();
                let mut list = vec![(Process::All, false)];
                let active = hilog::active_bundle();
                if !active.is_empty() {
                    list.push((Process::Current(active), false));
                }
                list.extend(untracked(hilog::choices));
                list
            });
            let items = computed(move || {
                let q = query.get().trim().to_lowercase();
                choices.with(|v| {
                    v.iter()
                        .filter_map(|(p, old)| {
                            let title = process_name(p, *old);
                            title
                                .to_lowercase()
                                .contains(&q)
                                .then(|| (p.clone(), title))
                        })
                        .collect::<Vec<_>>()
                })
            });
            let cursor = popup_selection(move || items.with(Vec::len));
            let choose = move |i: usize| {
                if let Some((choice, _)) = items.with_untracked(|v| v.get(i).cloned()) {
                    hilog::choose(choice);
                    open.set(false);
                }
            };
            let current = untracked(|| hilog::with(|t| t.filters.process.clone()));
            if let Some(i) = items.with_untracked(|v| v.iter().position(|(p, _)| *p == current)) {
                cursor.set(i);
            }
            let list_ref = element_ref();
            effect(move || {
                let i = cursor.get();
                if items.with(|v| i < v.len()) {
                    nsh_core::element::after_render(move || {
                        list_ref.scroll_to_index(
                            i as u32,
                            nsh_core::geometry::percentage(0.5),
                            px(0.),
                            false,
                        )
                    });
                }
            });
            col()
                .w(px(340.))
                .p_1p5()
                .child(
                    row()
                        .child(
                            text_field()
                                .test_id("hilog.process.search")
                                .auto_focus(true)
                                .flex_1()
                                .label(tr("hilog_sessions.find"))
                                .placeholder(tr_string("hilog_sessions.find"))
                                .value(move || query.get())
                                .on_change(move |value: &str| {
                                    query.set(value.into());
                                    cursor.set(0);
                                })
                                .submit_behavior(SubmitBehavior::Submit)
                                .on_submit(move |_: &str| choose(cursor.get_untracked())),
                        )
                        .child(
                            icon_button(
                                Lucide::RefreshCw,
                                tr("panels.refresh_devices"),
                                || false,
                                hilog::refresh_processes,
                            )
                            .disabled(move || {
                                loaded.get()
                                    || hilog::with(|t| t.archive.is_some())
                                    || store::hilog_device().is_none()
                            }),
                        ),
                )
                .child(when(
                    move || items.with(Vec::is_empty),
                    || label("hilog_sessions.none"),
                ))
                .child(
                    nsh_core::element::list(
                        move || items.with(Vec::len),
                        move |at| {
                            let active = move || cursor.get() == at.index();
                            let title = move || {
                                items.with(|v| {
                                    v.get(at.index()).map(|i| i.1.clone()).unwrap_or_default()
                                })
                            };
                            button()
                                .accessibility_label(title)
                                .focusable(false)
                                .on_press(move || choose(at.index()))
                                .w_full()
                                .h(px(25.))
                                .px_2()
                                .rounded(px(4.))
                                .selected(active)
                                .bg(move || item_background(active(), false))
                                .hover(|s| s.bg(move || item_background(active(), true)))
                                .child(
                                    text(title)
                                        .text_size(px(12.))
                                        .truncate()
                                        .text_color(move || crate::controls::item_color(active())),
                                )
                        },
                    )
                    .element_ref(&list_ref)
                    .estimated_item_size(px(25.))
                    .w_full()
                    .h(move || px(items.with(|v| v.len().min(9)) as f32 * 25.)),
                )
        },
    )
}

pub(super) fn presets() -> impl IntoElement {
    menu(
        "hilog.presets",
        Lucide::ListFilter,
        tr("hilog_sessions.presets"),
        false,
        |open| {
            let name = signal(String::new());
            let save = move || {
                let s = name.get_untracked();
                if !s.trim().is_empty() && !hilog::with(|t| t.filters.invalid()) {
                    hilog::save_preset(&s);
                    if hilog::presets().iter().any(|p| p == s.trim()) {
                        name.set(String::new());
                    }
                }
            };
            col()
                .w(px(328.))
                .p_2()
                .gap_2()
                .child(label("hilog_sessions.highlight"))
                .child(
                    text_field()
                        .test_id("hilog.highlight")
                        .auto_focus(true)
                        .placeholder(tr_string("hilog_sessions.highlight"))
                        .max_length(256)
                        .value(|| hilog::with(|t| t.filters.criteria.highlight.clone()))
                        .on_change(|s: &str| hilog::edit(|f| f.criteria.highlight = s.into())),
                )
                .child(label("hilog_sessions.hint"))
                .child(label("hilog_sessions.presets"))
                .child(
                    row()
                        .child(
                            text_field()
                                .test_id("hilog.preset.name")
                                .max_length(64)
                                .flex_1()
                                .placeholder(tr_string("hilog_sessions.name"))
                                .value(move || name.get())
                                .on_change(move |v: &str| name.set(v.into()))
                                .on_submit(move |_: &str| save()),
                        )
                        .child(
                            primary_button(tr("hilog_sessions.save"), save)
                                .test_id("hilog.preset.save")
                                .disabled(move || {
                                    name.with(|s| {
                                        s.trim().is_empty()
                                            || s.len() > 128
                                            || s.contains(char::is_control)
                                    }) || hilog::with(|t| t.filters.invalid())
                                }),
                        ),
                )
                .child(scroll().w_full().max_h(px(146.)).child(col().child(each(
                    hilog::presets,
                    |s| s.clone(),
                    move |entry, _| {
                        row()
                            .child(
                                secondary_button(
                                    move || SharedString::from(entry.get()),
                                    move || {
                                        hilog::apply_preset(&entry.get_untracked());
                                        open.set(false);
                                    },
                                )
                                .flex_1(),
                            )
                            .child(icon_button(
                                Lucide::Trash,
                                tr("hilog_sessions.remove"),
                                || false,
                                move || hilog::delete_preset(&entry.get_untracked()),
                            ))
                    },
                ))))
        },
    )
}

fn parse_options(
    capacity: &str,
    domain: &str,
    kind: Option<HiLogType>,
    level: Option<HiLogLevel>,
) -> Option<HiLogOptions> {
    let capacity = capacity.trim().parse().ok()?;
    if !(MIN_CAPACITY..=MAX_CAPACITY).contains(&capacity) {
        return None;
    }
    let d = domain.trim();
    let domain = if d.is_empty() {
        None
    } else {
        let d = d
            .strip_prefix("0x")
            .or_else(|| d.strip_prefix("0X"))
            .unwrap_or(d);
        if d.len() > 8 || !d.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let d = if d.len() == 6 && d.starts_with(['A', 'a', 'C', 'c']) {
            &d[1..]
        } else {
            d
        };
        Some(u32::from_str_radix(d, 16).ok()?)
    };
    Some(HiLogOptions {
        capacity,
        domain,
        kind,
        level,
    })
}

pub(super) fn acquisition() -> impl IntoElement {
    menu(
        "hilog.capture",
        Lucide::SlidersHorizontal,
        tr("hilog_sessions.capture"),
        false,
        |open| {
            let opts = untracked(hilog::options);
            let capacity = signal(opts.capacity.to_string());
            let domain = signal(opts.domain.map_or_else(String::new, |v| format!("{v:05X}")));
            let kind = signal(opts.kind);
            let level = signal(opts.level);
            let parsed =
                move || parse_options(&capacity.get(), &domain.get(), kind.get(), level.get());
            let mut types = row().child(scope_chip(
                tr("hilog_sessions.default"),
                move || kind.get().is_none(),
                move || kind.set(None),
            ));
            for (value, name) in [(HiLogType::App, "app"), (HiLogType::Core, "core")] {
                types = types.child(scope_chip(
                    name,
                    move || kind.get() == Some(value),
                    move || kind.set(Some(value)),
                ));
            }
            let mut levels = row().child(scope_chip(
                tr("hilog_sessions.default"),
                move || level.get().is_none(),
                move || level.set(None),
            ));
            for sev in [
                HiLogLevel::Debug,
                HiLogLevel::Info,
                HiLogLevel::Warn,
                HiLogLevel::Error,
                HiLogLevel::Fatal,
            ] {
                levels = levels.child(
                    scope_chip(
                        sev.as_char().to_string(),
                        move || level.get() == Some(sev),
                        move || level.set(Some(sev)),
                    )
                    .px_1p5(),
                );
            }
            col()
                .w(px(324.))
                .p_2()
                .gap_1p5()
                .child(label("hilog_sessions.capacity"))
                .child(
                    text_field()
                        .test_id("hilog.capacity")
                        .value(move || capacity.get())
                        .max_length(7)
                        .on_change(move |v: &str| capacity.set(v.into())),
                )
                .child(label("hilog_sessions.kind"))
                .child(types)
                .child(label("hilog_sessions.exact"))
                .child(levels)
                .child(label("hilog_sessions.domain"))
                .child(
                    text_field()
                        .test_id("hilog.device.domain")
                        .max_length(12)
                        .value(move || domain.get())
                        .on_change(move |v: &str| domain.set(v.into())),
                )
                .child(when(
                    move || parsed().is_none(),
                    || label("hilog_sessions.invalid"),
                ))
                .child(when(store::hilog_running, || {
                    label("hilog_sessions.restart")
                }))
                .child(
                    row()
                        .justify_end()
                        .child(secondary_button(tr("modals.cancel"), move || {
                            open.set(false)
                        }))
                        .child(
                            primary_button(tr("hilog_sessions.apply"), move || {
                                if let Some(next) = parsed() {
                                    hilog::configure(next);
                                    open.set(false);
                                }
                            })
                            .test_id("hilog.capture.apply")
                            .disabled(move || parsed().is_none() || hilog::with(|t| t.busy)),
                        ),
                )
        },
    )
}

pub(super) fn archives() -> impl IntoElement {
    menu(
        "hilog.archives",
        Lucide::FolderOpen,
        tr("hilog_sessions.archives"),
        false,
        |open| {
            untracked(hilog::list_archives);
            col()
                .w(px(350.))
                .p_2()
                .child(
                    row()
                        .child(label("hilog_sessions.archives"))
                        .child(view().flex_1())
                        .child(
                            icon_button(
                                Lucide::RefreshCw,
                                tr("hilog_sessions.refresh"),
                                || false,
                                hilog::list_archives,
                            )
                            .disabled(|| {
                                hilog::with(|t| t.busy) || store::hilog_device().is_none()
                            }),
                        ),
                )
                .child(when(
                    || store::hilog_device().is_none(),
                    || label("status.no_hdc_device"),
                ))
                .child(when(
                    || hilog::with(|t| t.busy),
                    || label("hilog_sessions.loading"),
                ))
                .child(when(
                    || hilog::with(|t| t.transfer()),
                    || secondary_button(tr("modals.cancel"), hilog::cancel_archive),
                ))
                .child(when(
                    || {
                        store::hilog_device().is_some()
                            && hilog::with(|t| {
                                !t.busy && t.archives.is_empty() && t.error.is_none()
                            })
                    },
                    || label("hilog_sessions.none"),
                ))
                .child(scroll().w_full().max_h(px(194.)).child(col().child(each(
                    || hilog::with(|t| t.archives.clone()),
                    |f| f.path.clone(),
                    move |file, _| {
                        secondary_button(
                            move || {
                                file.with(|f| {
                                    SharedString::from(format!(
                                        "{}  ·  {} KiB",
                                        f.name,
                                        f.size.div_ceil(1024)
                                    ))
                                })
                            },
                            move || {
                                hilog::open_archive(file.get_untracked());
                                open.set(false);
                            },
                        )
                        .disabled(|| hilog::with(|t| t.busy))
                    },
                ))))
        },
    )
}

pub(super) fn clear() -> impl IntoElement {
    menu(
        "hilog.device.clear",
        Lucide::Trash,
        tr("hilog_sessions.clear"),
        false,
        |open| {
            let tab = untracked(hilog::selected);
            let device = signal(untracked(store::hilog_device));
            col()
                .w(px(325.))
                .p_2()
                .gap_2()
                .child(
                    text(move || {
                        device
                            .get()
                            .unwrap_or_else(|| nsh_core::t!("status.no_hdc_device"))
                    })
                    .font_weight(FontWeight::SEMIBOLD),
                )
                .child(label("hilog_sessions.confirm"))
                .child(
                    row()
                        .justify_end()
                        .child(
                            secondary_button(tr("modals.cancel"), move || open.set(false))
                                .test_id("hilog.device.cancel"),
                        )
                        .child(
                            primary_button(tr("hilog_sessions.clear"), move || {
                                if let Some(id) = device.get_untracked() {
                                    hilog::clear_device(tab, id);
                                }
                                open.set(false);
                            })
                            .test_id("hilog.device.confirm")
                            .disabled(move || {
                                device.get().is_none()
                                    || store::hilog_device() != device.get()
                                    || hilog::selected() != tab
                                    || hilog::with(|t| t.busy)
                            }),
                        ),
                )
        },
    )
}

#[test]
fn capture_domains_are_hex_and_cannot_become_additional_shell_arguments() {
    let opts = parse_options(
        "50000",
        "A03D00",
        Some(HiLogType::App),
        Some(HiLogLevel::Warn),
    )
    .unwrap();
    assert_eq!(opts.domain, Some(0x3D00));
    assert_eq!(
        parse_options("1000", "0x03123", None, None).unwrap().domain,
        Some(0x3123)
    );
    assert!(parse_options("1000", "01 -r", None, None).is_none());
    assert!(parse_options("100001", "", None, None).is_none());
    assert!(parse_options("0", "", None, None).is_none());
}
