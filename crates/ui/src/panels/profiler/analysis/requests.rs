//! Per-application requests alongside the existing device traffic counters.
use super::{device, state};
use crate::{
    controls::{scope_chip, secondary_button, text_field},
    i18n::{tr, tr_string},
    plugins::background_task,
    services::app_services,
    store,
};
use nsh_base::{button, theme};
use nsh_core::prelude::*;
use open_deveco_core::{NetworkCapture, NetworkCaptureEntry as Entry};
use std::{sync::Arc, time::Duration};

#[derive(Default, Clone)]
struct Session {
    capture: Option<Arc<dyn NetworkCapture>>,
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
        self.epoch += 1;
        self.busy = false;
        self.capture = None;
    }
    fn append(&mut self, events: Vec<Entry>) {
        self.events.extend(events.into_iter().map(Arc::new));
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
fn target() -> (String, String) {
    let bundle = state().with(|s| s.bundle.trim().to_owned());
    (
        device().unwrap_or_default(),
        if bundle.is_empty() {
            store::hilog::active_bundle()
        } else {
            bundle
        },
    )
}
fn start() {
    let (id, bundle) = target();
    let services = app_services();
    let tools = store::current_toolchain();
    session().update(|s| {
        s.stop();
        s.busy = true;
        s.error.clear();
        s.events.clear();
        s.selected = None;
    });
    let epoch = session().with_untracked(|s| s.epoch);
    background_task(
        move |_| {
            services.device.configure_toolchain(&tools);
            services
                .profiler
                .inspect_network(&id, &bundle)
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
                    Err(e) => s.error = e,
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

fn recording() -> bool {
    session().with(|s| s.capture.is_some() || s.busy)
}
fn toolbar() -> impl IntoElement {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_1()
        .flex_wrap()
        .child(
            secondary_button(
                || {
                    if recording() {
                        tr("sandbox.stop")()
                    } else {
                        tr("sandbox.start")()
                    }
                },
                || {
                    if recording() {
                        session().update(Session::stop)
                    } else {
                        start()
                    }
                },
            )
            .disabled(|| {
                let (id, bundle) = target();
                id.is_empty() || bundle.is_empty()
            }),
        )
        .child(secondary_button(tr("sandbox.clear"), || {
            session().update(|s| {
                s.events.clear();
                s.selected = None;
                s.error.clear()
            })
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
    let visible = computed(|| {
        let window = super::charts::active_window();
        session().with(|s| s.filtered(window))
    });
    view()
        .w_full()
        .flex_col()
        .child(
            view()
                .w_full()
                .flex_row()
                .bg(|| theme().muted)
                .px_1()
                .gap_1()
                .child(text("URL").flex_1().text_size(px(12.)))
                .child(text(tr("sandbox.status")).w(px(50.)).text_size(px(12.)))
                .child(text(tr("sandbox.duration")).w(px(68.)).text_size(px(12.)))
                .child(text(tr("sandbox.waterfall")).w(px(108.)).text_size(px(12.))),
        )
        .child(scroll().max_h(px(174.)).w_full().child(dynamic(move || {
            let events = visible.get();
            let first = events.first().map_or(0, |e| e.start_ms);
            let end = events
                .iter()
                .map(|e| e.start_ms.saturating_add(e.duration_ms))
                .max()
                .unwrap_or(0);
            let scale = 103. / end.saturating_sub(first).max(1) as f32;
            let mut rows = view().w_full().flex_col();
            for item in events.into_iter().rev() {
                let select = item.clone();
                let active = item.clone();
                let offset = item.start_ms.saturating_sub(first) as f32 * scale;
                let width = (item.duration_ms as f32 * scale).clamp(3., 103.);
                let failed = item.status == 0 || item.status >= 400;
                rows = rows.child(
                    button()
                        .h(px(24.))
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
                            text(item.status.to_string())
                                .w(px(50.))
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
                                .w(px(68.)),
                        )
                        .child(
                            view()
                                .w(px(108.))
                                .flex_row()
                                .child(view().w(px(offset)))
                                .child(view().w(px(width)).h(px(8.)).rounded(px(2.)).bg(
                                    move || {
                                        if failed {
                                            theme().destructive
                                        } else {
                                            theme().ring
                                        }
                                    },
                                )),
                        ),
                );
            }
            rows
        })))
}

fn details() -> impl IntoElement {
    let mut tabs = view().w_full().flex_row().gap_1().flex_wrap();
    for (i, key) in ["sandbox.headers", "sandbox.request", "sandbox.response"]
        .into_iter()
        .enumerate()
    {
        tabs = tabs.child(scope_chip(
            tr(key),
            move || session().with(|s| s.tab == i),
            move || session().update(|s| s.tab = i),
        ));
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
                                e.method, e.url, e.status, e.duration_ms
                            )
                        })
                        .unwrap_or_default()
                })
            })
            .text_size(px(12.)),
        )
        .child(tabs.child(crate::controls::icon_button(
            crate::icons::Lucide::X,
            tr("sandbox.close"),
            || false,
            || session().update(|s| s.selected = None),
        )))
        .child(
            scroll().w_full().max_h(px(155.)).child(
                text(|| {
                    session().with(|s| {
                        let Some(e) = s.selected.as_ref() else {
                            return String::new();
                        };
                        match s.tab {
                            1 => e.request_body.clone(),
                            2 => e.response_body.clone(),
                            _ => format!(
                                "{}\n{}\n\n{}\n{}",
                                tr("sandbox.request_headers")(),
                                e.request_headers,
                                tr("sandbox.response_headers")(),
                                e.response_headers
                            ),
                        }
                    })
                })
                .text_size(px(12.))
                .text_color(|| theme().foreground),
            ),
        )
}

fn reset() {
    session().update(|s| {
        *s = Session {
            epoch: s.epoch + 1,
            ..Default::default()
        }
    });
}
pub(super) fn body() -> impl IntoElement {
    let previous = signal(None);
    effect(move || {
        let key = (store::current_project_root(), target());
        untracked(|| {
            if previous.get_untracked().as_ref() != Some(&key) {
                reset();
                previous.set(Some(key));
            }
        })
    });
    cleanup(reset);
    let _poll = set_interval(Duration::from_millis(750), poll);
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(toolbar())
        .child(when(
            || session().with(|s| !s.error.is_empty()),
            || super::error_banner(|| session().with(|s| s.error.clone().into())),
        ))
        .child(
            when(
                || session().with(|s| s.events.is_empty()),
                || {
                    text(tr("sandbox.diagnostics"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                },
            )
            .otherwise(|| {
                view()
                    .w_full()
                    .flex_row()
                    .flex_wrap()
                    .gap_1()
                    .child(when(
                        || session().with(|s| s.selected.is_some()),
                        || view().flex_1().min_w(px(254.)).child(details()),
                    ))
                    .child(view().flex_1().min_w(px(267.)).child(timeline()))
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
