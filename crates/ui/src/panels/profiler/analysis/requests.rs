//! Per-application requests alongside the existing device traffic counters.
use super::{device, state};
use crate::{
    controls::{button, scope_chip, secondary_button, text_field},
    i18n::{tr, tr_string},
    plugins::background_task,
    services::app_services,
    store,
};
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::{NetworkCapture, NetworkCaptureEntry as Entry};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

mod waterfall;

type Target = (String, String, Option<u32>);

#[derive(Default, Clone)]
struct Session {
    origin: Option<(std::path::PathBuf, Option<Target>)>,
    capture: Option<Arc<dyn NetworkCapture>>,
    cancel: Option<Arc<AtomicBool>>,
    hilog: bool,
    cleared_through: u64,
    events: Vec<Arc<Entry>>,
    selected: Option<Arc<Entry>>,
    busy: bool,
    epoch: u64,
    error: String,
    tab: usize,
    filter: String,
}
impl Session {
    fn stop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.epoch += 1;
        self.busy = false;
        self.capture = None;
    }
    fn clear(&mut self) {
        self.cleared_through = self
            .events
            .iter()
            .filter_map(|e| e.request_id)
            .max()
            .unwrap_or(self.cleared_through);
        self.events.clear();
        self.selected = None;
        self.error.clear();
    }

    fn append(&mut self, events: Vec<Entry>) {
        for item in events {
            let item = Arc::new(item);
            if let Some(id) = item.request_id {
                if id <= self.cleared_through {
                    continue;
                }
                if self
                    .selected
                    .as_ref()
                    .is_some_and(|e| e.request_id == Some(id))
                {
                    self.selected = Some(item.clone());
                }
                if let Some(row) = self.events.iter_mut().find(|e| e.request_id == Some(id)) {
                    *row = item;
                    continue;
                }
            }
            self.events.push(item);
        }
        self.events.sort_by_key(|e| e.start_ms);
        self.events.drain(..self.events.len().saturating_sub(256));
    }
    fn filtered(&self, window: Option<(f64, f64)>) -> Vec<Arc<Entry>> {
        let f = self.filter.trim().to_lowercase();
        let origin = self.events.first().map_or(0, |e| e.start_ms);
        self.events
            .iter()
            .filter(|e| {
                let text_ok = f.is_empty()
                    || e.url.to_lowercase().contains(&f)
                    || e.method.to_lowercase().contains(&f)
                    || e.status.to_string().contains(&f);
                let time_ok = match window {
                    None => true,
                    Some((t0, t1)) => {
                        let start = e.start_ms.saturating_sub(origin) as f64;
                        let end = start + e.duration_ms as f64;
                        end >= t0 && start <= t1
                    }
                };
                text_ok && time_ok
            })
            .cloned()
            .collect()
    }
}

fn session() -> Signal<Session> {
    crate::projects::local::<Session>()
}
fn target() -> Option<Target> {
    let id = device()?;
    let bundle = super::bundle();
    state().with(|s| {
        if id.is_empty() || bundle.is_empty() {
            return None;
        }
        let pid = if let Some((selected_id, process)) = &s.selected {
            if selected_id != &id || process.bundle_name != bundle {
                return None;
            }
            Some(process.pid)
        } else {
            None
        };
        Some((id, bundle, pid))
    })
}
fn start() {
    if crate::companion::supported() {
        super::error(tr("companion.desktop")());
        return;
    }
    let Some((id, bundle, pid)) = target() else {
        super::error(tr(if device().is_none() {
            "panels.profiler_no_device"
        } else {
            "panels.profiler_target"
        })());
        return;
    };
    let services = app_services();
    let tools = store::current_toolchain();
    let cancel = Arc::new(AtomicBool::new(false));
    session().update(|s| {
        s.stop();
        s.origin = Some((
            store::current_project_root(),
            Some((id.clone(), bundle.clone(), pid)),
        ));
        s.cancel = Some(cancel.clone());
        s.clear();
        s.cleared_through = 0;
        s.busy = true;
    });
    let (epoch, hilog) = session().with_untracked(|s| (s.epoch, s.hilog));
    background_task(
        move |_| {
            services.device.configure_toolchain(&tools);
            if cancel.load(Ordering::Acquire) {
                return Err(String::new());
            }
            if hilog {
                services.profiler.inspect_network(&id, &bundle)
            } else {
                services
                    .profiler
                    .inspect_ark_network(&id, &bundle, pid, cancel)
            }
            .map_err(|e| e.to_string())
        },
        move |result| {
            session().update(|s| {
                if s.epoch != epoch {
                    return;
                }
                s.busy = false;
                match result {
                    Ok(log) => s.capture = Some(log),
                    Err(e) => {
                        s.stop();
                        s.error = e
                    }
                }
            });
            poll();
        },
    );
}
fn poll() {
    let Some((capture, epoch)) =
        session().with_untracked(|s| (!s.busy).then_some((s.capture.clone()?, s.epoch)))
    else {
        return;
    };
    session().update(|s| s.busy = true);
    background_task(
        move |_| capture.drain().map_err(|e| e.to_string()),
        move |r| {
            session().update(|s| {
                if s.epoch != epoch {
                    return;
                }
                s.busy = false;
                match r {
                    Ok(events) => s.append(events),
                    Err(e) => {
                        s.stop();
                        s.error = e;
                    }
                }
            })
        },
    );
}

pub(super) fn recording() -> bool {
    session().with(|s| s.capture.is_some() || s.busy)
}
pub(super) fn has_results() -> bool {
    recording() || session().with(|s| !s.events.is_empty() || !s.error.is_empty())
}
pub(super) fn can_toggle() -> bool {
    recording() || target().is_some()
}

pub(super) fn toggle() {
    if recording() {
        session().update(Session::stop);
    } else {
        start();
    }
}

fn source(hilog: bool) -> impl IntoElement {
    let key = if hilog {
        "net_capture.hilog"
    } else {
        "net_capture.inspector"
    };
    scope_chip(
        tr(key),
        move || session().with(|s| s.hilog == hilog),
        move || {
            if !recording() && session().with_untracked(|s| s.hilog != hilog) {
                reset((store::current_project_root(), target()));
                session().update(|s| s.hilog = hilog);
            }
        },
    )
    .test_id(key)
    .disabled(recording)
}

fn failed(item: &Entry) -> bool {
    !item.error.is_empty() || item.status >= 400 || (item.complete && item.status == 0)
}

fn status(item: &Entry) -> String {
    match (item.status, item.complete) {
        (0, false) => "…".into(),
        (0, true) => "×".into(),
        (s, _) => s.to_string(),
    }
}

fn toolbar() -> impl IntoElement {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_1()
        .flex_wrap()
        .child(source(false))
        .child(source(true))
        .child(
            secondary_button(
                || {
                    if recording() {
                        tr("sandbox.stop")()
                    } else {
                        tr("sandbox.start")()
                    }
                },
                toggle,
            )
            .test_id("network-record")
            .disabled(|| !can_toggle()),
        )
        .child(secondary_button(tr("sandbox.clear"), || {
            session().update(Session::clear)
        }))
        .child(
            text_field()
                .flex_1()
                .min_w(px(150.))
                .placeholder(tr_string("sandbox.filter"))
                .value(|| session().with(|s| s.filter.clone()))
                .on_change(|v: &str| session().update(|s| s.filter = v.to_owned())),
        )
}

fn timeline() -> impl IntoElement {
    const STATUS: f32 = 68.;
    const DURATION: f32 = 86.;
    let visible = computed(|| {
        let window = state()
            .with(|s| s.report.as_ref().and_then(|r| r.kind))
            .filter(|&kind| kind == super::Kind::Network)
            .and_then(|_| super::charts::active_window());
        session().with(|s| s.filtered(window))
    });
    let table = view()
        .w_full()
        .min_w(px(460.))
        .flex_shrink_0()
        .flex_col()
        .child(
            view()
                .w_full()
                .flex_row()
                .bg(|| theme().muted)
                .px_1()
                .gap_1()
                .child(text(tr("net_capture.url")).flex_1().text_size(px(12.)))
                .child(
                    text(tr("sandbox.status"))
                        .w(px(STATUS))
                        .flex_shrink_0()
                        .text_size(px(12.)),
                )
                .child(
                    text(tr("sandbox.duration"))
                        .w(px(DURATION))
                        .flex_shrink_0()
                        .text_size(px(12.)),
                )
                .child(
                    text(tr("sandbox.waterfall"))
                        .w(px(waterfall::WIDTH))
                        .flex_shrink_0()
                        .text_size(px(12.)),
                ),
        )
        .child(scroll().max_h(px(174.)).w_full().child(dynamic(move || {
            let events = visible.get();
            let first = events.first().map_or(0, |e| e.start_ms);
            let end = events
                .iter()
                .map(|e| e.start_ms.saturating_add(e.duration_ms))
                .max()
                .unwrap_or(0);
            let total = end.saturating_sub(first);
            let mut rows = view().w_full().flex_col();
            for (index, item) in events.into_iter().rev().enumerate() {
                let select = item.clone();
                let active = item.clone();
                let failed = failed(&item);
                rows = rows.child(
                    button()
                        .test_id(&format!("network-row-{index}"))
                        .h(px(24.))
                        .flex_shrink_0()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .px_1()
                        .bg(move || {
                            if session().with(|s| {
                                s.selected.as_ref().is_some_and(|a| Arc::ptr_eq(a, &active))
                            }) {
                                theme().accent
                            } else {
                                theme().card
                            }
                        })
                        .hover(|s| s.bg(|| theme().muted))
                        .on_press(move || session().update(|s| s.selected = Some(select.clone())))
                        .child(
                            text(format!("{}  {}", item.method, item.url))
                                .text_size(px(12.))
                                .flex_1()
                                .min_w(px(0.))
                                .truncate(),
                        )
                        .child(
                            text(status(&item))
                                .w(px(STATUS))
                                .flex_shrink_0()
                                .text_size(px(12.))
                                .text_color(move || {
                                    if failed {
                                        theme().destructive
                                    } else {
                                        theme().foreground
                                    }
                                }),
                        )
                        .child(
                            text(format!("{} ms", item.duration_ms))
                                .text_size(px(12.))
                                .flex_shrink_0()
                                .w(px(DURATION))
                                .truncate(),
                        )
                        .child(waterfall::summary(&item, first, total)),
                );
            }
            rows
        })));
    scroll().horizontal().w_full().child(table)
}

fn details() -> impl IntoElement {
    let mut tabs = view().w_full().flex_row().gap_1().flex_wrap();
    for (i, key) in [
        "sandbox.headers",
        "sandbox.request",
        "sandbox.response",
        "sandbox.waterfall",
    ]
    .into_iter()
    .enumerate()
    {
        tabs = tabs.child(
            scope_chip(
                tr(key),
                move || session().with(|s| s.tab == i),
                move || session().update(|s| s.tab = i),
            )
            .test_id(&format!("network-tab-{i}")),
        );
    }
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(
            text(|| {
                session().with(|s| {
                    s.selected
                        .as_ref()
                        .map(|e| {
                            format!(
                                "{} {}   {}   {} ms",
                                e.method,
                                e.url,
                                if e.error.is_empty() {
                                    status(e)
                                } else {
                                    e.error.clone()
                                },
                                e.duration_ms
                            )
                        })
                        .unwrap_or_default()
                })
            })
            .w_full()
            .truncate()
            .text_size(px(12.)),
        )
        .child(tabs.child(crate::controls::icon_button(
            crate::icons::Lucide::X,
            tr("sandbox.close"),
            || false,
            || session().update(|s| s.selected = None),
        )))
        .child(scroll().w_full().max_h(px(170.)).child(
            when(|| session().with(|s| s.tab == 3), waterfall::detail).otherwise(|| {
                view().w_full().selectable(true).child(
                    text(|| {
                        session().with(|s| {
                            let Some(e) = s.selected.as_ref() else {
                                return String::new();
                            };
                            let content = match s.tab {
                                1 => e.request_body.clone(),
                                2 => e.response_body.clone(),
                                _ => format!(
                                    "{}\n{}\n\n{}\n{}",
                                    tr("sandbox.request_headers")(),
                                    e.request_headers,
                                    tr("sandbox.response_headers")(),
                                    e.response_headers
                                ),
                            };
                            if content.is_empty() {
                                tr_string("net_capture.empty")()
                            } else {
                                content
                            }
                        })
                    })
                    .w_full()
                    .text_size(px(12.))
                    .text_color(|| theme().foreground),
                )
            }),
        ))
}

fn reset(origin: (std::path::PathBuf, Option<Target>)) {
    session().update(|s| {
        s.stop();
        *s = Session {
            origin: Some(origin),
            epoch: s.epoch,
            hilog: s.hilog,
            ..Default::default()
        }
    });
}
pub(super) fn observe_target() {
    effect(|| {
        let key = (store::current_project_root(), target());
        if session().with_untracked(|s| s.origin.as_ref() != Some(&key)) {
            reset(key);
        }
    });
    // The collector belongs to the tool window, not to a particular report
    // layout. Opening a capture can itself replace a visible heap report.
    cleanup(|| session().update(Session::stop));
}
pub(super) fn body() -> impl IntoElement {
    let _poll = set_interval(Duration::from_millis(350), poll);
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(toolbar())
        .child(
            text(tr("net_capture.privacy"))
                .w_full()
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        )
        .child(when(
            || session().with(|s| !s.error.is_empty()),
            || super::error_banner(|| session().with(|s| s.error.clone().into())),
        ))
        .child(
            when(
                || session().with(|s| s.events.is_empty()),
                || {
                    when(
                        || super::displayed_kind() == super::Kind::Network,
                        || {
                            text(|| {
                                session().with(|s| {
                                    if s.capture.is_some() {
                                        tr("net_capture.waiting")()
                                    } else if s.busy {
                                        tr("net_capture.connecting")()
                                    } else if s.hilog {
                                        tr("sandbox.diagnostics")()
                                    } else {
                                        tr("net_capture.authorize")()
                                    }
                                })
                            })
                            .w_full()
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground)
                        },
                    )
                },
            )
            .otherwise(|| {
                let narrow = signal(false);
                view()
                    .w_full()
                    .min_w(px(0.))
                    .flex_row()
                    .on_layout(move |bounds: &Bounds<Points>| {
                        narrow.set(bounds.size.width < px(800.))
                    })
                    .style_when(move || narrow.get(), |s| s.flex_col())
                    .gap_1()
                    .child(
                        view()
                            .min_w(px(0.))
                            .w_full()
                            .style_when(move || !narrow.get(), |s| s.flex_1())
                            .child(timeline()),
                    )
                    .child(when(
                        || session().with(|s| s.selected.is_some()),
                        move || {
                            view()
                                .min_w(px(0.))
                                .w_full()
                                .style_when(move || !narrow.get(), |s| s.w(relative(0.40)))
                                .child(details())
                        },
                    ))
            }),
        )
}

#[test]
fn orders_bounded_requests_and_filters_without_changing_selection() {
    let mut s = Session::default();
    s.append(
        (0..260)
            .rev()
            .map(|i| Entry {
                start_ms: i,
                duration_ms: 20,
                method: "GET".into(),
                url: format!("https://example.test/{i}"),
                status: if i == 12 { 404 } else { 200 },
                request_body: String::new(),
                response_body: String::new(),
                request_headers: String::new(),
                response_headers: String::new(),
                complete: true,
                ..Default::default()
            })
            .collect(),
    );
    assert_eq!(s.events.len(), 256);
    assert_eq!(s.events[0].start_ms, 4);
    s.selected = Some(s.events[0].clone());
    s.filter = "404".into();
    assert_eq!(s.filtered(None)[0].start_ms, 12);
    assert_eq!(s.selected.unwrap().start_ms, 4);
}

#[cfg(test)]
mod tests;
