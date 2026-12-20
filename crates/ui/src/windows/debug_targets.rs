//! Confirm deployment targets and open offline debugger inputs without touching live devices.
use super::{tool_window, window_title_bar};
use crate::{
    controls::{labeled_checkbox, primary_button, secondary_button, text_field},
    i18n::{tr, tr_string},
    icons::Lucide,
    store,
};
use nsh_base::theme;
use nsh_core::{desktop::WindowKind, file_dialog::OpenDialog, prelude::*};
use std::{collections::BTreeSet, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Devices,
    Core,
}
#[derive(Clone, Default)]
struct Draft {
    mode: Option<Kind>,
    selected: BTreeSet<String>,
    dump: String,
    symbols: String,
    error: String,
}
fn draft() -> Signal<Draft> {
    crate::projects::local::<Draft>()
}
pub(crate) fn is_open() -> bool {
    draft().with(|d| d.mode.is_some())
}
fn close() {
    draft().set(Draft::default());
}
pub(crate) fn devices() {
    draft().set(Draft {
        mode: Some(Kind::Devices),
        selected: store::run_targets().into_iter().collect(),
        ..Default::default()
    });
    store::refresh_devices();
}
pub(crate) fn core() {
    if store::build_busy() || store::debug_active() {
        return;
    }
    draft().set(Draft {
        mode: Some(Kind::Core),
        ..Default::default()
    });
}
fn disabled() -> bool {
    draft().with(|d| match d.mode {
        Some(Kind::Core) => {
            d.dump.trim().is_empty() || store::debug_active() || store::build_busy()
        }
        Some(Kind::Devices) => {
            d.selected.is_empty()
                || d.selected.iter().any(|id| {
                    !store::devices()
                        .iter()
                        .any(|v| v.state == open_deveco_core::DeviceState::Online && v.id == *id)
                })
        }
        None => true,
    })
}
fn accept() {
    if disabled() {
        return;
    }
    let d = draft().get_untracked();
    close();
    match d.mode {
        Some(Kind::Core) => store::open_dump(
            d.dump.into(),
            (!d.symbols.is_empty()).then(|| PathBuf::from(d.symbols)),
        ),
        Some(Kind::Devices) => store::set_run_targets(d.selected.into_iter().collect()),
        None => {}
    }
}
fn browse(folder: bool) {
    spawn(async move {
        let dialog = if folder {
            OpenDialog::folders()
        } else {
            OpenDialog::files()
        };
        let result = pick_paths(dialog).await;
        draft().update(|d| {
            if d.mode != Some(Kind::Core) {
                return;
            }
            match result {
                Ok(Some(paths)) => {
                    if let Some(path) = paths.first() {
                        let value = path.to_string_lossy().into_owned();
                        if folder {
                            d.symbols = value
                        } else {
                            d.dump = value
                        }
                    }
                }
                Ok(None) => {}
                Err(e) => d.error = e.to_string(),
            }
        })
    });
}
fn field(key: &'static str, folder: bool) -> View {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .child(text(tr(key)).w(px(128.)).text_size(px(13.)))
        .child(
            text_field()
                .flex_1()
                .min_w(px(0.))
                .test_id(key)
                .auto_focus(!folder)
                .value(move || {
                    draft().with(|d| {
                        if folder {
                            d.symbols.clone()
                        } else {
                            d.dump.clone()
                        }
                    })
                })
                .on_change(move |v: &str| {
                    draft().update(|d| {
                        if folder {
                            d.symbols = v.into()
                        } else {
                            d.dump = v.into()
                        }
                    })
                })
                .on_submit(|_: &str| accept()),
        )
        .child(secondary_button(tr("modals.browse"), move || {
            browse(folder)
        }))
}
fn targets() -> View {
    view()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .gap_2()
        .child(scroll().flex_1().min_h(px(0.)).child(
            view().w_full().p_2().flex_col().gap_2().child(dynamic(|| {
                let mut items = vec![];
                for v in store::devices()
                    .into_iter()
                    .filter(|v| v.state == open_deveco_core::DeviceState::Online)
                {
                    let label = store::device_label(&v.name, &v.id);
                    let id = v.id;
                    let check = id.clone();
                    items.push(
                        labeled_checkbox(
                            move || label.clone(),
                            move || draft().with(|d| d.selected.contains(&check)),
                            move |on| {
                                draft().update(|d| {
                                    if on {
                                        d.selected.insert(id.clone());
                                    } else {
                                        d.selected.remove(&id);
                                    }
                                })
                            },
                        )
                        .into_element(),
                    );
                }
                if items.is_empty() {
                    items.push(text(tr("status.no_device")).into_element());
                }
                items
            })),
        ))
        .child(secondary_button(
            tr("panels.refresh_devices"),
            store::refresh_devices,
        ))
}
fn dialog(kind: Kind, title: &'static str) -> impl IntoElement {
    let core = kind == Kind::Core;
    tool_window(
        if core { "debug-core" } else { "debug-targets" },
        WindowKind::Dialog,
        if core { (640., 235.) } else { (510., 368.) },
        tr_string(title),
        move || draft().with(|d| d.mode == Some(kind)),
        |show| {
            if !show {
                close()
            }
        },
        move || {
            crate::modals::dismiss_on_escape(close);
            let form = if core {
                view()
                    .flex_1()
                    .flex_col()
                    .gap_2()
                    .child(field("debugger.dump_file", false))
                    .child(field("debugger.symbols", true))
                    .child(
                        text(|| draft().with(|d| d.error.clone()))
                            .text_color(|| theme().destructive),
                    )
            } else {
                targets()
            };
            view()
                .size_full()
                .flex_col()
                .bg(|| theme().sidebar)
                .text_color(|| theme().foreground)
                .child(window_title_bar(
                    if core {
                        Lucide::Bug
                    } else {
                        Lucide::Smartphone
                    },
                    tr(title),
                    None,
                ))
                .child(
                    view()
                        .flex_1()
                        .min_h(px(0.))
                        .p_3()
                        .gap_2()
                        .flex_col()
                        .child(form)
                        .child(
                            view()
                                .w_full()
                                .flex_row()
                                .gap_2()
                                .justify_end()
                                .child(secondary_button(tr("modals.cancel"), close))
                                .child(
                                    primary_button(tr("modals.ok"), accept)
                                        .test_id(if core {
                                            "debug.open-core"
                                        } else {
                                            "debug.select-devices"
                                        })
                                        .disabled(disabled),
                                ),
                        ),
                )
        },
    )
}
pub(crate) fn windows() -> impl IntoElement {
    view()
        .child(dialog(Kind::Core, "debugger.dump"))
        .child(dialog(Kind::Devices, "debugger.multiple"))
}
