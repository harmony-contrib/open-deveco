//! Connection controls are only mounted by hosts exposing a pairing service.
use crate::{
    controls::{
        modal_backdrop, modal_shell, primary_button, secondary_button, text_field, tool_title,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store,
};
use nsh_base::theme;
use nsh_core::prelude::*;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    time::Duration,
};

#[derive(Clone, Default)]
struct Pairing {
    open: bool,
    endpoint: String,
    key: String,
    paired: Option<PathBuf>,
    result: Option<std::rc::Rc<Receiver<bool>>>,
    failed: bool,
}

fn state() -> Signal<Pairing> {
    crate::projects::local()
}
pub(crate) fn supported() -> bool {
    app_services().build.companion().is_some()
}
pub(crate) fn visible() -> bool {
    crate::projects::try_local::<Pairing>().is_some_and(|s| s.with(|p| p.open))
}
fn busy() -> bool {
    state().with(|s| s.result.is_some())
}
fn paired() -> bool {
    state().with(|s| s.paired.is_some())
}
pub(crate) fn show() {
    let services = app_services();
    let Some(node) = services.build.companion() else {
        return;
    };
    state().update(|s| {
        s.paired = node.connected_root();
        s.open = true;
        s.failed = false;
    });
}
fn close() {
    if !busy() {
        state().update(|s| {
            s.open = false;
            s.key.clear();
        });
    }
}

/// Do not submit a build or deploy from another project to a paired node.
pub(crate) fn needs_node() -> bool {
    let services = app_services();
    let Some(node) = services.build.companion() else {
        return false;
    };
    if node.connected_root().as_deref() == Some(store::current_project_root().as_path()) {
        return false;
    }
    show();
    true
}

fn connect() {
    if busy() {
        return;
    }
    let services = app_services();
    let Some(node) = services.build.companion() else {
        return;
    };
    if node.connected_root().is_some() {
        node.disconnect();
        state().update(|s| {
            s.paired = None;
            s.key.clear();
            s.failed = false;
        });
        store::refresh_devices();
        store::testing::refresh();
        return;
    }
    let root = store::current_project_root();
    let (tx, rx) = mpsc::channel();
    let mut key = String::new();
    state().update(|s| {
        s.result = Some(std::rc::Rc::new(rx));
        s.failed = false;
        key = std::mem::take(&mut s.key);
    });
    let url = state().with_untracked(|s| s.endpoint.clone());
    std::thread::spawn(move || {
        let ok = services
            .build
            .companion()
            .is_some_and(|node| node.connect(&root, &url, &key).is_ok());
        let _ = tx.send(ok);
    });
}

fn poll() {
    let result = state().with_untracked(|s| {
        s.result.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(ok) => Some(ok),
            Err(mpsc::TryRecvError::Disconnected) => Some(false),
            Err(mpsc::TryRecvError::Empty) => None,
        })
    });
    let root = app_services()
        .build
        .companion()
        .and_then(|node| node.connected_root());
    if result.is_none() && state().with_untracked(|s| s.paired == root) {
        return;
    }
    state().update(|s| {
        s.paired = root;
        if let Some(ok) = result {
            s.result = None;
            s.failed = !ok;
            s.open = !ok;
        }
    });
    store::refresh_devices();
    store::testing::refresh();
}

pub(crate) fn layer() -> impl IntoElement {
    when(supported, || {
        poll();
        let _poll = set_interval(Duration::from_millis(400), poll);
        when(visible, dialog)
    })
}

fn dialog() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    let fields = || {
        view()
            .w_full()
            .flex_col()
            .gap_2()
            .child(text(tr("companion.endpoint")))
            .child(
                text_field()
                    .test_id("node-endpoint")
                    .w_full()
                    .placeholder(tr_string("companion.example"))
                    .value(|| state().with(|s| s.endpoint.clone()))
                    .on_change(|value: &str| state().update(|s| s.endpoint = value.to_owned())),
            )
            .child(text(tr("companion.code")))
            .child(
                text_field()
                    .test_id("node-key")
                    .w_full()
                    .masked(true)
                    .value(|| state().with(|s| s.key.clone()))
                    .on_change(|value: &str| state().update(|s| s.key = value.to_owned())),
            )
    };
    modal_backdrop(
        tr("companion.title"),
        modal_shell(540.)
            .p_4()
            .gap_3()
            .child(tool_title(Lucide::Laptop, tr("companion.title")))
            .child(text(tr("companion.guide")).w_full().text_size(px(13.)))
            .child(
                text(tr("companion.trust"))
                    .w_full()
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            )
            .child(when(paired, || {
                text(|| {
                    state().with(|s| {
                        s.paired
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default()
                    })
                })
                .w_full()
                .truncate()
            }))
            .child(when(|| !paired() && !busy(), fields))
            .child(when(busy, || text(tr("companion.connecting"))))
            .child(when(
                || state().with(|s| s.failed),
                || {
                    text(tr("companion.failed"))
                        .test_id("node-failed")
                        .w_full()
                        .text_color(|| theme().destructive)
                },
            ))
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(secondary_button(tr("modals.cancel"), close).disabled(busy))
                    .child(
                        primary_button(
                            || {
                                if paired() {
                                    tr("companion.disconnect")()
                                } else {
                                    tr("companion.connect")()
                                }
                            },
                            connect,
                        )
                        .test_id("node-connect")
                        .disabled(|| {
                            busy()
                                || (!paired()
                                    && state().with(|s| {
                                        s.endpoint.trim().is_empty() || s.key.trim().is_empty()
                                    }))
                        }),
                    ),
            ),
    )
}

pub(crate) fn terminal_unavailable() -> bool {
    let services = app_services();
    services.build.companion().is_some_and(|node| {
        if node.has_local_terminal() {
            return false;
        }
        state().with(|s| s.paired.as_deref() != Some(store::current_project_root().as_path()))
    })
}

pub(crate) fn guide() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .p_4()
        .gap_2()
        .flex_col()
        .items_center()
        .justify_center()
        .child(
            text(tr("companion.sandbox"))
                .text_size(px(13.))
                .text_color(|| theme().muted_foreground),
        )
        .child(primary_button(tr("companion.title"), show).test_id("companion-guide"))
}
