//! Diagnostics describe the active window's plugin host and installation generation.
use super::controller::{background_task, catalog, mutate, ui_state};
use crate::{
    controls::{primary_button, secondary_button},
    i18n::{tr, tr_string},
    icons::Lucide,
    windows::{tool_window, window_title_bar},
};
use nsh_base::theme;
use nsh_core::{desktop::WindowKind, prelude::*};
use open_deveco_core::plugin::PluginDiagnostic;

#[derive(Clone, Default)]
struct Diagnosis {
    open: bool,
    data: Vec<PluginDiagnostic>,
    error: Option<String>,
    request: u64,
    revision: u64,
}
fn state() -> Signal<Diagnosis> {
    crate::projects::local()
}
fn close() {
    state().update(|s| s.open = false)
}
pub(crate) fn is_open() -> bool {
    state().with(|s| s.open)
}
pub(crate) fn show() {
    state().update(|s| {
        s.open = true;
        s.request += 1;
        s.error = None;
    });
    let id = state().with_untracked(|s| s.request);
    background_task(
        |host| Ok(host.diagnostics()),
        move |result| {
            state().update(|s| {
                if s.open && id == s.request {
                    match result {
                        Ok(data) => {
                            s.revision += 1;
                            s.data = data;
                        }
                        Err(e) => s.error = Some(e),
                    }
                }
            });
        },
    );
}

fn cell(value: String, width: f32) -> View {
    let mut c = view()
        .h_full()
        .min_w(px(0.))
        .px_2()
        .justify_center()
        .border_r_1()
        .border_color(|| theme().border);
    if width == 0. {
        c = c.flex_1()
    } else {
        c = c.w(px(width)).flex_shrink_0()
    }
    c.tooltip(crate::controls::hint_tooltip_with_max_width(
        SharedString::from(value.clone()),
        480.,
    ))
    .child(text(value).truncate().text_size(px(12.5)))
}

fn row() -> View {
    view()
        .w_full()
        .h(px(36.))
        .flex_row()
        .items_center()
        .border_b_1()
        .border_color(|| theme().border)
}

#[derive(Clone, PartialEq)]
struct PluginRow {
    name: String,
    id: String,
    version: String,
    error: Option<String>,
    authorized: bool,
}

fn plugin_row(p: PluginRow, d: Option<PluginDiagnostic>) -> View {
    let label = p.name;
    let id = p.id;
    let stat = |f: fn(&PluginDiagnostic) -> String| d.as_ref().map(f).unwrap_or_else(|| "—".into());
    let error = d
        .as_ref()
        .and_then(|s| s.recent_error.clone())
        .or(p.error)
        .unwrap_or_default();
    let action = if p.authorized {
        secondary_button(tr("plugins.disable"), move || {
            let id = id.clone();
            mutate(move |host| host.set_enabled(&id, false));
        })
        .disabled(|| ui_state().with(|s| s.busy))
        .into_element()
    } else {
        text(tr("plugins.disabled"))
            .text_color(|| theme().muted_foreground)
            .text_size(px(12.))
            .into_element()
    };
    row()
        .child(cell(label, 160.))
        .child(cell(p.version, 90.))
        .child(cell(
            stat(|d| format!("{:.2} ms", d.load_micros as f64 / 1000.)),
            108.,
        ))
        .child(cell(stat(|d| d.timeouts.to_string()), 88.))
        .child(cell(stat(|d| d.traps.to_string()), 76.))
        .child(cell(error, 0.))
        .child(
            view()
                .w(px(148.))
                .items_center()
                .justify_center()
                .child(action),
        )
}

fn content() -> View {
    crate::modals::dismiss_on_escape(close);
    view()
        .size_full()
        .flex_col()
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(window_title_bar(
            Lucide::Bug,
            tr("maintenance.plugins"),
            None,
        ))
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .flex_col()
                .p_3()
                .gap_3()
                .child(
                    view()
                        .flex_1()
                        .min_h(px(0.))
                        .w_full()
                        .flex_col()
                        .border_1()
                        .border_color(|| theme().border)
                        .bg(|| theme().background)
                        .child(
                            row()
                                .bg(|| theme().sidebar)
                                .child(cell(nsh_core::t!("maintenance.name"), 160.))
                                .child(cell(nsh_core::t!("maintenance.version"), 90.))
                                .child(cell(nsh_core::t!("maintenance.load"), 108.))
                                .child(cell(nsh_core::t!("maintenance.timeouts"), 88.))
                                .child(cell(nsh_core::t!("maintenance.traps"), 76.))
                                .child(cell(nsh_core::t!("maintenance.error"), 0.))
                                .child(cell(nsh_core::t!("maintenance.operation"), 148.)),
                        )
                        .child(when(
                            || catalog().plugins.is_empty(),
                            || {
                                view()
                                    .flex_1()
                                    .items_center()
                                    .justify_center()
                                    .child(text(tr("maintenance.empty")))
                            },
                        ))
                        .child(scroll().w_full().flex_1().min_h(px(0.)).child(
                            view().w_full().flex_col().child(each(
                                || {
                                    let c = catalog();
                                    state().with(|s| {
                                        c.plugins
                                            .iter()
                                            .map(|p| {
                                                (
                                                    (c.generation, s.revision),
                                                    PluginRow {
                                                        name: p.name.clone(),
                                                        id: p.id.clone(),
                                                        version: p.version.clone(),
                                                        error: p.error.clone(),
                                                        authorized: p.authorized,
                                                    },
                                                    s.data.iter().find(|d| d.id == p.id).cloned(),
                                                )
                                            })
                                            .collect::<Vec<_>>()
                                    })
                                },
                                |(generation, p, _)| (*generation, p.id.clone()),
                                |item, _| {
                                    let (_, p, d) = item.get_untracked();
                                    plugin_row(p, d)
                                },
                            )),
                        )),
                )
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(|| {
                                state()
                                    .with(|s| s.error.clone())
                                    .or_else(|| ui_state().with(|s| s.error.clone()))
                                    .unwrap_or_default()
                            })
                            .flex_1()
                            .truncate()
                            .text_color(|| theme().destructive),
                        )
                        .child(secondary_button(tr("maintenance.refresh"), show))
                        .child(primary_button(tr("prefs.ok"), close).min_w(px(72.))),
                ),
        )
}

pub(crate) fn plugin_window() -> impl IntoElement {
    tool_window(
        "plugin-diagnosis",
        WindowKind::Dialog,
        (1000., 500.),
        tr_string("maintenance.plugins"),
        || state().with(|s| s.open),
        |open| {
            if !open {
                close()
            }
        },
        content,
    )
}
