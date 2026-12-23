//! Local Emulator tab and owned device creation dialog.
mod controls;
use super::*;
use crate::controls::{
    button, icon_button, icon_menu, menu_action, menu_divider, primary_button, primary_icon_button,
    progress_bar, secondary_button, text_field, with_context_menu,
};
use crate::store::emulator::{self as model, Page, state};

use open_deveco_core::{
    DeviceState, EmulatorBackend, EmulatorCommand as Command, EmulatorStatus as Status,
};

const LOCAL_ACTIONS_WIDTH: f32 = 370.;

fn row() -> View {
    view().flex_row().items_center().gap_2().min_w(px(0.))
}
fn caption(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(12.))
        .text_color(|| theme().muted_foreground)
}
fn footer() -> View {
    row()
        .w_full()
        .px_4()
        .py_3()
        .border_t_1()
        .border_color(|| theme().border)
        .flex_shrink_0()
}
fn heading(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
}
fn tab(key: &'static str, which: tools::Tab) -> impl IntoElement {
    let selected = move || tools::tab() == which;
    button()
        .test_id(key)
        .selected(selected)
        .on_press(move || tools::select(which))
        .h(px(36.))
        .items_center()
        .justify_center()
        .px_3()
        .border_b_1()
        .border_color(move || {
            if selected() {
                theme().ring
            } else {
                theme().background
            }
        })
        .hover(|s| s.bg(|| theme().accent))
        .child(
            text(tr(key))
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if selected() {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}
pub(super) fn tabs() -> impl IntoElement {
    row()
        .w_full()
        .px_3()
        .border_b_1()
        .border_color(|| theme().border)
        .flex_wrap()
        .child(tab("emulator.local", tools::Tab::Local))
        .child(tab("emulator.online", tools::Tab::Online))
        .child(when(
            || crate::services::app_services().device.has_remote_provider(),
            || tab("device_tools.remote", tools::Tab::Remote),
        ))
        .child(tab("device_tools.apps", tools::Tab::Applications))
}

fn status(status: Status) -> &'static str {
    match status {
        Status::Stopped => "emulator.stopped",
        Status::Starting => "emulator.starting",
        Status::Running => "emulator.running",
        Status::Stopping => "emulator.stopping",
        Status::Error => "emulator.error",
    }
}
fn problem() -> impl IntoElement {
    let msg = || state().with(|s| SharedString::from(s.error.clone()));
    when(
        move || !msg().is_empty(),
        move || {
            text(msg)
                .px_4()
                .py_2()
                .w_full()
                .truncate()
                .text_color(|| theme().destructive)
                .text_size(px(12.))
                .tooltip(crate::controls::hint_tooltip_with_max_width(msg, 500.))
        },
    )
}
fn hardware_icon(kind: &str) -> Lucide {
    match kind {
        "2in1" => Lucide::Laptop,
        "tablet" => Lucide::Tablet,
        "foldable" => Lucide::PanelsLeftBottom,
        "wearable" => Lucide::Watch,
        _ => Lucide::Smartphone,
    }
}

pub(super) fn list() -> impl IntoElement {
    let search = signal(String::new());
    let filtered = move || {
        let q = search.get().trim().to_lowercase();
        model::instances()
            .into_iter()
            .filter(|d| q.is_empty() || d.spec.name.to_lowercase().contains(&q))
            .collect::<Vec<_>>()
    };
    let directory =
        || state().with(|s| SharedString::from(s.inventory.directory.display().to_string()));
    view()
        .flex_col()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .child(
            row()
                .px_4()
                .py_2()
                .w_full()
                .bg(|| theme().sidebar)
                .child(heading("emulator.devices"))
                .child(view().flex_1())
                .child(
                    text_field()
                        .w(px(204.))
                        .test_id("emulator.filter")
                        .label(tr("emulator.filter"))
                        .placeholder(crate::i18n::tr_string("emulator.filter"))
                        .value(move || search.get())
                        .on_change(move |v: &str| search.set(v.into())),
                )
                .child(when(model::busy, || caption("emulator.working")))
                .child(
                    icon_button(
                        Lucide::RefreshCw,
                        tr("panels.refresh_devices"),
                        || false,
                        || model::refresh(false),
                    )
                    .disabled(model::busy),
                ),
        )
        .child(when(|| model::page() == Page::List, download_progress))
        .child(problem())
        .child(
            row()
                .px_4()
                .h(px(31.))
                .w_full()
                .border_b_1()
                .border_color(|| theme().border)
                .child(view().flex_1().child(caption("emulator.name")))
                .child(view().w(px(150.)).child(caption("emulator.version")))
                .child(view().w(px(110.)).child(caption("profiles.resolution")))
                .child(view().w(px(109.)).child(caption("panels.device_status")))
                .child(
                    view()
                        .w(px(LOCAL_ACTIONS_WIDTH))
                        .child(caption("emulator.actions")),
                ),
        )
        .child(
            scroll().min_h(px(0.)).flex_1().w_full().child(
                view()
                    .w_full()
                    .flex_col()
                    .child(when(
                        || model::instances().is_empty(),
                        || {
                            view()
                                .w_full()
                                .items_center()
                                .justify_center()
                                .gap_2()
                                .py_8()
                                .child(lucide_icon(Lucide::MonitorSmartphone, 36., || {
                                    color(theme().muted_foreground)
                                }))
                                .child(heading("emulator.empty"))
                                .child(caption("emulator.empty_hint"))
                        },
                    ))
                    .child(when(
                        move || !model::instances().is_empty() && filtered().is_empty(),
                        || view().p_4().child(caption("emulator.no_results")),
                    ))
                    .child(each(
                        filtered,
                        |d| d.id.clone(),
                        |item, _| {
                            let spec = item.get_untracked().spec;
                            let row_key = item.get_untracked().id;
                            let managed = spec.provider == EmulatorBackend::OhosQemu;
                            let running = move || item.get().status == Status::Running;
                            let live = move || {
                                matches!(
                                    item.get().status,
                                    Status::Starting | Status::Running | Status::Stopping
                                )
                            };
                            let detail =
                                move || item.with(|d| SharedString::from(d.detail.clone()));
                            let serial = move || model::serial(&item.get());
                            let ready = move || serial().is_some();
                            let online = move || {
                                serial().is_some_and(|id| {
                                    store::devices()
                                        .iter()
                                        .any(|d| d.id == id && d.state == DeviceState::Online)
                                })
                            };
                            let act = move |page| move || model::action(item.get_untracked(), page);
                            let id = move || item.get_untracked().id;
                            let mut menu =
                                icon_menu(Lucide::EllipsisVertical, "emulator.actions", 27.)
                                    .child(
                                        menu_action(tr("emulator.cold"), move || {
                                            model::start(id(), true)
                                        })
                                        .disabled(move || live() || model::busy()),
                                    )
                                    .child(
                                        menu_action(tr("emulator.restart"), move || {
                                            model::execute(Command::Restart(id()))
                                        })
                                        .disabled(move || !running() || model::busy()),
                                    )
                                    .child(menu_action(tr("emulator.logs"), act(Page::Log)));
                            if managed {
                                menu = menu
                                    .child(menu_divider())
                                    .child(
                                        menu_action(tr("emulator.clone"), act(Page::Clone))
                                            .disabled(model::busy),
                                    )
                                    .child(
                                        menu_action(tr("emulator.wipe"), act(Page::Wipe))
                                            .disabled(move || live() || model::busy()),
                                    )
                                    .child(
                                        menu_action(tr("emulator.delete"), act(Page::Delete))
                                            .disabled(move || live() || model::busy()),
                                    );
                            }
                            let mut context_items = Vec::new();
                            for action in actions() {
                                let target_item = item;
                                context_items.push(action_menu_item(
                                    action,
                                    ready,
                                    online,
                                    move || model::serial(&target_item.get()).unwrap_or_default(),
                                ));
                            }
                            let row_view = row()
                                .test_id(&format!("emulator.row-{row_key}"))
                                .w_full()
                                .h(px(62.))
                                .px_4()
                                .border_b_1()
                                .border_color(|| theme().border)
                                .hover(|s| s.bg(|| theme().accent))
                                .child(
                                    row()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .gap_3()
                                        .child(lucide_icon(hardware_icon(&spec.kind), 22., || {
                                            color(theme().muted_foreground)
                                        }))
                                        .child(
                                            view()
                                                .flex_col()
                                                .flex_1()
                                                .min_w(px(0.))
                                                .gap_1()
                                                .child(
                                                    text(move || item.get().spec.name)
                                                        .tooltip(crate::controls::hint_tooltip(
                                                            move || {
                                                                SharedString::from(
                                                                    item.get().spec.name,
                                                                )
                                                            },
                                                        ))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_size(px(13.))
                                                        .truncate(),
                                                )
                                                .child(
                                                    text(move || {
                                                        item.with(|d| {
                                                            format!(
                                                                "{} · {} MB · {} GB",
                                                                d.spec.kind,
                                                                d.spec.memory_mb,
                                                                d.spec.storage_gb
                                                            )
                                                        })
                                                    })
                                                    .truncate()
                                                    .text_size(px(11.5))
                                                    .text_color(|| theme().muted_foreground),
                                                )
                                                .child(when(
                                                    move || serial().is_some(),
                                                    move || {
                                                        text(move || serial().unwrap_or_default())
                                                            .test_id(&format!(
                                                                "emulator.serial-{}",
                                                                item.get_untracked().id
                                                            ))
                                                            .truncate()
                                                            .text_size(px(11.))
                                                            .text_color(|| theme().muted_foreground)
                                                    },
                                                )),
                                        ),
                                )
                                .child(
                                    view()
                                        .w(px(150.))
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            text(if managed {
                                                "OpenHarmony"
                                            } else {
                                                "DevEco Studio"
                                            })
                                            .text_size(px(12.5)),
                                        )
                                        .child(
                                            text(move || {
                                                item.with(|d| match d.spec.api_version {
                                                    Some(api) => {
                                                        format!("API {api} · {}", d.spec.arch)
                                                    }
                                                    None => format!(
                                                        "{} · {}",
                                                        d.spec.version, d.spec.arch
                                                    ),
                                                })
                                            })
                                            .text_size(px(11.5))
                                            .text_color(|| theme().muted_foreground)
                                            .truncate(),
                                        ),
                                )
                                .child(
                                    text(move || {
                                        item.with(|d| {
                                            format!("{} × {}", d.spec.width, d.spec.height)
                                        })
                                    })
                                    .w(px(110.))
                                    .truncate()
                                    .text_size(px(12.)),
                                )
                                .child(
                                    row()
                                        .w(px(109.))
                                        .gap_1p5()
                                        .child(view().w(px(7.)).h(px(7.)).rounded_full().bg(
                                            move || match item.get().status {
                                                Status::Running => {
                                                    crate::icons::Tone::Success.color()
                                                }
                                                Status::Error => theme().destructive,
                                                Status::Stopped => theme().muted_foreground,
                                                _ => theme().ring,
                                            },
                                        ))
                                        .child(
                                            text(move || tr(status(item.get().status))())
                                                .text_size(px(12.))
                                                .truncate(),
                                        )
                                        .tooltip(
                                            crate::controls::hint_tooltip_with_max_width(
                                                detail, 360.,
                                            )
                                            .disabled(
                                                move || item.with(|d| d.detail.trim().is_empty()),
                                            ),
                                        ),
                                )
                                .child(
                                    row()
                                        .w(px(LOCAL_ACTIONS_WIDTH))
                                        .gap_1()
                                        .justify_end()
                                        .child(when(running, move || {
                                            let suffix =
                                                serial().unwrap_or_else(|| item.get_untracked().id);
                                            let mut bar =
                                                view().flex_row().items_center().gap_0p5();
                                            for action in actions() {
                                                let target_item = item;
                                                bar = bar.child(action_button(
                                                    action,
                                                    format!("{}-{}", action.test_key(), suffix),
                                                    ready,
                                                    online,
                                                    move || {
                                                        model::serial(&target_item.get())
                                                            .unwrap_or_default()
                                                    },
                                                ));
                                            }
                                            bar
                                        }))
                                        .child(when(
                                            move || !live(),
                                            move || {
                                                icon_button(
                                                    Lucide::Play,
                                                    tr("emulator.start"),
                                                    || false,
                                                    move || model::start(id(), false),
                                                )
                                                .test_id(&format!(
                                                    "emulator.start-{}",
                                                    item.get_untracked().id
                                                ))
                                                .disabled(model::busy)
                                            },
                                        ))
                                        .child(when(live, move || {
                                            icon_button(
                                                Lucide::Square,
                                                tr("emulator.stop"),
                                                || false,
                                                move || model::execute(Command::Stop(id())),
                                            )
                                            .test_id(&format!(
                                                "emulator.stop-{}",
                                                item.get_untracked().id
                                            ))
                                            .disabled(
                                                move || {
                                                    model::busy()
                                                        || item.get().status == Status::Stopping
                                                },
                                            )
                                        }))
                                        .child(when(running, move || {
                                            icon_button(
                                                Lucide::SlidersHorizontal,
                                                tr("extended.title"),
                                                || false,
                                                act(Page::Controls),
                                            )
                                            .test_id("extended.open")
                                            .disabled(model::busy)
                                        }))
                                        .child(when(
                                            move || !running(),
                                            move || {
                                                if managed {
                                                    icon_button(
                                                        Lucide::Pencil,
                                                        tr("emulator.edit"),
                                                        || false,
                                                        act(Page::Edit),
                                                    )
                                                    .disabled(move || model::busy() || live())
                                                    .into_element()
                                                } else {
                                                    view().w(px(26.)).into_element()
                                                }
                                            },
                                        ))
                                        .child(menu),
                                );
                            with_context_menu(row_view, context_items)
                        },
                    ))
                    .child(when(
                        || state().with(|s| !s.inventory.warnings.is_empty()),
                        || {
                            text(|| state().with(|s| s.inventory.warnings.join("\n")))
                                .text_size(px(12.))
                                .p_3()
                                .text_color(|| theme().destructive)
                        },
                    )),
            ),
        )
        .child(
            footer()
                .child(
                    view()
                        .flex_col()
                        .min_w(px(0.))
                        .flex_1()
                        .gap_1()
                        .child(caption("emulator.location"))
                        .child(
                            text(directory)
                                .text_size(px(12.))
                                .truncate()
                                .tooltip(crate::controls::hint_tooltip(directory)),
                        ),
                )
                .child(
                    secondary_button(tr("emulator.folder"), model::location).disabled(|| {
                        model::busy() || model::instances().iter().any(|d| d.pid.is_some())
                    }),
                )
                .child(
                    primary_icon_button(Lucide::Plus, tr("emulator.new"), model::new_device)
                        .test_id("emulator.new")
                        .disabled(model::busy),
                ),
        )
}

pub(super) fn controls_dialog() -> impl IntoElement {
    controls::dialog()
}
fn wizard_open() -> bool {
    !matches!(model::page(), Page::List | Page::Controls)
}
pub(super) fn is_open() -> bool {
    wizard_open() || controls::is_open()
}
pub(super) fn dialog() -> impl IntoElement {
    tool_window(
        "open-deveco-emulator-wizard",
        WindowKind::Dialog,
        (750., 520.),
        || nsh_core::t!(model::page().title()),
        wizard_open,
        |open| {
            if !open {
                cancel_dialog()
            }
        },
        dialog_content,
    )
}
fn cancel_dialog() {
    if model::page() == Page::RemoveImage {
        model::go(Page::Images);
    } else {
        model::dismiss();
    }
}
fn dialog_content() -> impl IntoElement {
    crate::modals::dismiss_on_escape(cancel_dialog);
    view()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .h_full()
        .flex_col()
        .bg(|| theme().background)
        .text_color(|| theme().foreground)
        .child(window_title_bar(
            Lucide::MonitorSmartphone,
            || tr(model::page().title())(),
            None,
        ))
        .child(when(
            || matches!(model::page(), Page::Hardware | Page::Images | Page::Details),
            || {
                let mut steps = row().w_full().px_5().py_3().bg(|| theme().sidebar);
                for (i, (page, key)) in [
                    (Page::Hardware, "emulator.hardware"),
                    (Page::Images, "emulator.images"),
                    (Page::Details, "emulator.details"),
                ]
                .into_iter()
                .enumerate()
                {
                    if i > 0 {
                        steps = steps.child(lucide_icon(Lucide::ChevronRight, 14., || {
                            color(theme().muted_foreground)
                        }));
                    }
                    steps = steps.child(
                        text(move || format!("{}. {}", i + 1, tr(key)()))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || {
                                if model::page() == page {
                                    theme().ring
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                    );
                }
                steps
            },
        ))
        .child(when(|| model::page() == Page::Hardware, hardware))
        .child(when(|| model::page() == Page::Images, images))
        .child(when(
            || matches!(model::page(), Page::Details | Page::Edit | Page::Clone),
            form,
        ))
        .child(when(
            || matches!(model::page(), Page::Wipe | Page::Delete | Page::RemoveImage),
            || {
                view()
                    .flex_1()
                    .p_5()
                    .gap_3()
                    .child(
                        text(|| {
                            state().with(|s| {
                                if s.page == Page::RemoveImage {
                                    s.inventory
                                        .images
                                        .iter()
                                        .find(|i| i.id == s.image)
                                        .map(|img| {
                                            format!("{} · {} · {}", img.version, img.arch, img.kind)
                                        })
                                        .unwrap_or_default()
                                } else {
                                    s.name.clone()
                                }
                            })
                        })
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        text(|| {
                            tr(if model::page() == Page::RemoveImage {
                                "emulator.confirm_image"
                            } else if model::page() == Page::Wipe {
                                "emulator.confirm_wipe"
                            } else {
                                "emulator.confirm_delete"
                            })()
                        })
                        .text_size(px(13.)),
                    )
            },
        ))
        .child(when(
            || model::page() == Page::Log,
            || {
                scroll().flex_1().min_h(px(0.)).w_full().child(
                    text(|| {
                        state().with(|s| {
                            if s.log.is_empty() {
                                nsh_core::t!("emulator.no_logs")
                            } else {
                                s.log.clone()
                            }
                        })
                    })
                    .text_size(px(12.))
                    .p_4()
                    .w_full(),
                )
            },
        ))
        .child(problem())
        .child(
            footer()
                .child(when(
                    || model::page() == Page::Log,
                    || secondary_button(tr("panels.refresh_devices"), model::load_log),
                ))
                .child(view().flex_1())
                .child(secondary_button(
                    || {
                        tr(if model::page() == Page::Log {
                            "emulator.close"
                        } else {
                            "modals.cancel"
                        })()
                    },
                    cancel_dialog,
                ))
                .child(when(
                    || matches!(model::page(), Page::Details | Page::Images),
                    || {
                        secondary_button(tr("modals.previous"), || {
                            model::go(if model::page() == Page::Images {
                                Page::Hardware
                            } else {
                                Page::Images
                            })
                        })
                        .disabled(model::busy)
                    },
                ))
                .child(when(
                    || model::page() == Page::Hardware,
                    || {
                        primary_button(tr("modals.next"), model::choose_images)
                            .test_id("emulator.to_images")
                    },
                ))
                .child(when(
                    || model::page() == Page::Images,
                    || {
                        primary_button(tr("modals.next"), model::details)
                            .test_id("emulator.to_details")
                            .disabled(|| !model::image_selected() || model::busy())
                    },
                ))
                .child(when(
                    || {
                        matches!(
                            model::page(),
                            Page::Edit
                                | Page::Details
                                | Page::Clone
                                | Page::Delete
                                | Page::Wipe
                                | Page::RemoveImage
                        )
                    },
                    || {
                        primary_button(
                            || {
                                tr(match model::page() {
                                    Page::Delete => "emulator.delete",
                                    Page::RemoveImage => "emulator.remove_image",
                                    Page::Wipe => "emulator.wipe",
                                    Page::Details => "emulator.finish",
                                    _ => "modals.ok",
                                })()
                            },
                            model::submit,
                        )
                        .test_id("emulator.apply")
                        .disabled(model::busy)
                    },
                )),
        )
}

fn hardware() -> impl IntoElement {
    let mut body = view()
        .w_full()
        .flex_col()
        .p_4()
        .gap_2()
        .child(heading("emulator.hardware"))
        .child(caption("emulator.provider"));
    for (kind, key) in [
        ("phone", "emulator.phone"),
        ("2in1", "emulator.pc"),
        ("tablet", "emulator.tablet"),
        ("foldable", "emulator.foldable"),
        ("wearable", "extended.wearable"),
    ] {
        let selected = move || state().with(|s| s.kind == kind);
        body = body.child(
            button()
                .w_full()
                .h(px(49.))
                .flex_row()
                .items_center()
                .gap_3()
                .px_3()
                .rounded(px(5.))
                .test_id(key)
                .selected(selected)
                .on_press(move || model::hardware(kind))
                .bg(move || item_background(selected(), false))
                .hover(|s| s.bg(move || item_background(selected(), true)))
                .border_1()
                .border_color(move || {
                    if selected() {
                        theme().ring
                    } else {
                        theme().border
                    }
                })
                .child(lucide_icon(hardware_icon(kind), 21., || {
                    color(theme().foreground)
                }))
                .child(heading(key))
                .child(view().flex_1())
                .child(
                    text(move || {
                        state().with(|s| {
                            let installed = s
                                .inventory
                                .images
                                .iter()
                                .filter(|i| i.kind == kind && i.installed.is_some())
                                .count();
                            format!("{}  {installed}", nsh_core::t!("emulator.installed"))
                        })
                    })
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
                )
                .child(when(selected, || {
                    lucide_icon(Lucide::Check, 16., || color(theme().ring))
                })),
        );
    }
    scroll().w_full().flex_1().min_h(px(0.)).child(body)
}

fn images() -> impl IntoElement {
    view()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .child(
            row()
                .w_full()
                .px_4()
                .py_2()
                .child(heading("emulator.images"))
                .child(view().flex_1())
                .child(when(
                    || model::busy() && !state().with(|s| s.downloading),
                    || caption("emulator.working"),
                ))
                .child(
                    secondary_icon_button(Lucide::RefreshCw, tr("emulator.catalog"), || {
                        model::refresh(true)
                    })
                    .disabled(model::busy),
                ),
        )
        .child(
            scroll().w_full().flex_1().min_h(px(0.)).child(
                view()
                    .px_4()
                    .gap_1()
                    .w_full()
                    .flex_col()
                    .child(when(
                        || model::images().is_empty() && !model::busy(),
                        || {
                            view()
                                .p_4()
                                .gap_2()
                                .child(heading("emulator.no_images"))
                                .child(caption("emulator.alternative"))
                        },
                    ))
                    .child(each(
                        model::images,
                        |i| i.id.clone(),
                        |image, _| {
                            let selected = move || state().with(|s| s.image == image.get().id);
                            let installed = move || image.get().installed.is_some();
                            let select =
                                move || state().update(|s| s.image = image.get_untracked().id);
                            row()
                                .w_full()
                                .h(px(51.))
                                .px_2()
                                .border_b_1()
                                .border_color(|| theme().border)
                                .rounded(px(4.))
                                .bg(move || item_background(selected(), false))
                                .hover(move |s| s.bg(move || item_background(selected(), true)))
                                .child(
                                    button()
                                        .flex_1()
                                        .h_full()
                                        .flex_row()
                                        .gap_3()
                                        .items_center()
                                        .selected(selected)
                                        .focus_visible(|s| {
                                            s.outline(px(2.)).outline_color(|| theme().ring)
                                        })
                                        .disabled(move || !installed())
                                        .on_press(select)
                                        .child(lucide_icon(
                                            move || {
                                                if selected() {
                                                    Lucide::CircleDot
                                                } else {
                                                    Lucide::Circle
                                                }
                                            },
                                            15.,
                                            || color(theme().ring),
                                        ))
                                        .child(
                                            text(move || {
                                                image.with(|i| match i.api_version {
                                                    Some(api) => {
                                                        format!("API {api} · {}", i.version)
                                                    }
                                                    None => format!("OpenHarmony  {}", i.version),
                                                })
                                            })
                                            .text_size(px(13.))
                                            .flex_1()
                                            .truncate(),
                                        )
                                        .child(
                                            text(move || image.get().arch)
                                                .w(px(78.))
                                                .text_size(px(12.)),
                                        )
                                        .child(
                                            text(move || {
                                                format!(
                                                    "{:.2} GiB",
                                                    image.get().bytes as f64 / 1073741824.
                                                )
                                            })
                                            .text_size(px(12.))
                                            .w(px(80.)),
                                        ),
                                )
                                .child(
                                    row()
                                        .w(px(138.))
                                        .justify_end()
                                        .child(when(installed, || caption("emulator.installed")))
                                        .child(when(
                                            move || image.get().removable,
                                            move || {
                                                icon_button(
                                                    Lucide::Trash,
                                                    tr("emulator.remove_image"),
                                                    || false,
                                                    move || {
                                                        let img = image.get_untracked();
                                                        state().update(|s| {
                                                            s.image = img.id;
                                                            s.page = Page::RemoveImage;
                                                            s.error.clear();
                                                        })
                                                    },
                                                )
                                                .disabled(move || {
                                                    model::busy()
                                                        || model::instances().iter().any(|d| {
                                                            Some(&d.spec.image)
                                                                == image.get().installed.as_ref()
                                                        })
                                                })
                                            },
                                        ))
                                        .child(when(
                                            move || !installed(),
                                            move || {
                                                secondary_icon_button(
                                                    Lucide::Download,
                                                    tr("emulator.download"),
                                                    move || {
                                                        select();
                                                        model::execute(Command::Download(
                                                            image.get_untracked().id,
                                                        ))
                                                    },
                                                )
                                                .disabled(model::busy)
                                            },
                                        )),
                                )
                        },
                    )),
            ),
        )
        .child(download_progress())
}

fn download_progress() -> impl IntoElement {
    let progress = || state().with(|s| s.inventory.download.clone());
    when(
        || state().with(|s| s.downloading),
        move || {
            let ratio =
                move || progress().map_or(0., |p| 100. * p.received as f32 / p.total.max(1) as f32);
            row()
                .px_4()
                .py_2()
                .w_full()
                .child(
                    view()
                        .flex_1()
                        .gap_1()
                        .child(
                            text(move || {
                                if ratio() >= 100. {
                                    nsh_core::t!("emulator.installing")
                                } else {
                                    format!("{:.1}%", ratio())
                                }
                            })
                            .text_size(px(12.)),
                        )
                        .child(progress_bar(ratio, || theme().ring)),
                )
                .child(secondary_button(tr("emulator.pause"), model::cancel))
        },
    )
}
fn field(key: &'static str, index: Option<usize>) -> impl IntoElement {
    row()
        .w_full()
        .child(view().w(px(186.)).child(caption(key)))
        .child(
            text_field()
                .test_id(key)
                .flex_1()
                .value(move || {
                    state().with(|s| index.map_or_else(|| s.name.clone(), |i| s.values[i].clone()))
                })
                .on_change(move |v: &str| {
                    state().update(|s| {
                        if let Some(i) = index {
                            s.values[i] = v.to_owned();
                        } else {
                            s.name = v.to_owned();
                        }
                        s.error.clear();
                    })
                }),
        )
}
fn form() -> impl IntoElement {
    let mut fields = view()
        .w_full()
        .flex_col()
        .p_5()
        .gap_3()
        .child(heading("emulator.details"))
        .child(
            text(|| {
                state().with(|s| {
                    s.inventory
                        .images
                        .iter()
                        .find(|i| i.id == s.image)
                        .map(|i| format!("OpenHarmony · {} · {} · {}", i.kind, i.version, i.arch))
                        .unwrap_or_else(|| nsh_core::t!("emulator.no_images"))
                })
            })
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground),
        )
        .child(field("emulator.name", None));
    if state().with_untracked(|s| s.page) == Page::Clone {
        fields = fields.child(caption("emulator.clone_hint"));
    } else {
        for (index, key) in [
            "emulator.cpu",
            "emulator.memory",
            "emulator.storage",
            "emulator.width",
            "emulator.height",
        ]
        .into_iter()
        .enumerate()
        {
            fields = fields.child(field(key, Some(index)));
        }
        fields = fields.child(
            crate::controls::scope_chip(
                tr("extended.audio"),
                || state().with(|s| s.host_audio),
                || state().update(|s| s.host_audio = !s.host_audio),
            )
            .test_id("extended.audio"),
        );
    }
    scroll().w_full().flex_1().min_h(px(0.)).child(fields)
}

#[cfg(test)]
mod tests;
