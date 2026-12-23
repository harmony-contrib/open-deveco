use super::super::super::time;
use super::*;
use open_deveco_core::{MonitorSample, TraceSpan};
use std::collections::BTreeMap;

type Metric = (
    &'static str,
    &'static str,
    fn(&MonitorSample) -> Option<f64>,
);
const METRICS: [Metric; 7] = [
    ("profile_view.cpu", "%", |v| v.cpu_percent),
    ("panels.profiler_memory", "MiB", |v| v.pss_mib),
    ("profile_view.ark", "MiB", |v| v.ark_mib),
    ("profile_view.native", "MiB", |v| v.native_mib),
    ("profile_view.fps", "FPS", |v| v.fps),
    ("profile_view.discharge", "mW", |v| v.device_mw),
    ("panels.profiler_network", "KiB/s", |v| v.network_kib_s),
];

pub(super) fn monitor(
    report: &ProfileReport,
    width: f32,
    window: Option<(f64, f64)>,
) -> impl IntoElement {
    let duration = report.duration_ms.max(1) as f64;
    let mut lanes = view()
        .w(px(width))
        .flex_col()
        .gap_1()
        .child(time::ruler(width, duration));
    let drag = signal(None::<(f32, f32)>);
    for (i, (key, unit, metric)) in METRICS.into_iter().enumerate() {
        let samples: Vec<_> = report
            .monitor
            .iter()
            .filter_map(|s| {
                Some(ProfilePoint {
                    time_ms: s.time_ms,
                    value: metric(s)?,
                })
            })
            .collect();
        let latest = report
            .monitor
            .last()
            .and_then(metric)
            .map_or_else(|| "—".into(), |v| format!("{v:.2} {unit}"));
        let label = tr(key)();
        let maximum = samples.iter().map(|p| p.value).fold(f64::EPSILON, f64::max);
        let mut bars = view()
            .relative()
            .w(px(width))
            .h(px(26.))
            .overflow_hidden()
            .bg(|| theme().muted)
            .test_id(&format!("profiler.lane-{i}"));
        let mut offsets = vec![];
        let bins = peaks(&samples, width);
        let step = (width / bins.len().max(1) as f32).clamp(1., 12.);
        for (_, p) in bins {
            let left = (p.time_ms / duration) as f32 * (width - step).max(0.);
            let bar = element_ref();
            offsets.push((bar, left));
            let visible = point_in_window(p.time_ms, window);
            let tip = format!("{} · {:.0} ms · {:.2} {unit}", label, p.time_ms, p.value);
            bars = bars.child(
                button()
                    .element_ref(&bar)
                    .absolute()
                    .left(px(left))
                    .bottom(px(0.))
                    .w(px(step))
                    .h(px((p.value / maximum * 24.).clamp(1., 24.) as f32))
                    .bg(move || {
                        let color = match i {
                            0 | 4 => theme().ring,
                            1..=3 => crate::theme::success(),
                            _ => crate::theme::warning(),
                        };
                        if visible { color } else { color.opacity(0.25) }
                    })
                    .tooltip(hint_tooltip(SharedString::from(tip.clone())))
                    .on_press(move || select(&tip)),
            );
        }
        bars = bars.child(
            view()
                .absolute()
                .inset_0()
                .pointer_events(PointerEvents::None)
                .child(dynamic(move || {
                    if let Some((a, b)) = drag.get() {
                        view()
                            .absolute()
                            .top(px(0.))
                            .bottom(px(0.))
                            .left(px(a.min(b)))
                            .w(px((a - b).abs()))
                            .bg(|| theme().primary.opacity(0.24))
                    } else {
                        view()
                    }
                })),
        );
        lanes = lanes
            .child(caption(format!("{label} · {latest}")))
            .child(brush_interaction(bars, offsets, drag, width, duration));
    }
    let lanes = time::track_hover(lanes, width, duration)
        .relative()
        .child(time::overlay(width, duration, "profiler.monitor-hairline"));
    scroll().horizontal().w_full().child(lanes)
}

pub(super) fn allocations(report: &ProfileReport, options: &Options) -> impl IntoElement {
    let mut list = view()
        .test_id("profiler.allocations")
        .flex_col()
        .w_full()
        .gap_1();
    let query = options.query.to_lowercase();
    let mut sites = report
        .allocations
        .iter()
        .filter(|a| query.is_empty() || a.stack.iter().any(|s| s.to_lowercase().contains(&query)));
    let limit = (options.pages + 1) * 100;
    for site in sites.by_ref().take(limit) {
        let path = site.stack.join(" → ");
        let count = if site.count > 0 {
            format!(" × {}", site.count)
        } else {
            String::new()
        };
        let title = format!("{} B{count} · {path}", site.bytes);
        list = list.child(
            button()
                .w_full()
                .on_press(move || select(&path))
                .child(text(title).w_full().truncate().text_size(px(12.))),
        );
    }
    if sites.next().is_some() {
        list = list.child(secondary_button(tr("profile_view.more"), || {
            super::options().update(|s| s.pages += 1)
        }));
    }
    list
}

fn pipeline(spans: &[TraceSpan], limit: f64) -> HashMap<u64, (&TraceSpan, &TraceSpan)> {
    let mut cycles = HashMap::<u64, [Option<&TraceSpan>; 2]>::new();
    for s in spans {
        if let Some(id) = s.vsync {
            let slot = &mut cycles.entry(id).or_default()[usize::from(s.render_service)];
            if slot.is_none_or(|previous| s.duration_ms > previous.duration_ms) {
                *slot = Some(s);
            }
        }
    }
    cycles
        .into_iter()
        .filter_map(|(id, [app, rs])| {
            let (app, rs) = (app?, rs?);
            if app.duration_ms.max(rs.duration_ms) > limit {
                Some((id, (app, rs)))
            } else {
                None
            }
        })
        .collect()
}

pub(super) fn threads(
    report: &ProfileReport,
    width: f32,
    high: bool,
    window: Option<(f64, f64)>,
    query: &str,
) -> impl IntoElement {
    let mut groups = BTreeMap::new();
    let scale = width / report.duration_ms.max(1) as f32;
    let limit = budget(high);
    let cycles = pipeline(&report.spans, limit);
    let mut lanes = view()
        .test_id("profile-thread-lanes")
        .flex_col()
        .w(px(width))
        .gap_1();
    let mut matches = report.spans.iter().filter(|s| {
        overlaps_window(s.start_ms, s.duration_ms, window)
            && (query.is_empty()
                || s.name.to_lowercase().contains(query)
                || s.thread.to_lowercase().contains(query))
    });
    let page = options().with(|o| o.pages);
    for s in matches.by_ref().take((page + 1) * 1000) {
        groups
            .entry((s.pid, s.tid, &s.thread, s.depth))
            .or_insert_with(Vec::new)
            .push(s);
    }
    for ((pid, tid, thread, depth), spans) in groups {
        let pid = pid.map_or_else(|| "—".into(), |v| v.to_string());
        lanes = lanes.child(caption(format!(
            "{thread} · PID {pid} / TID {tid} · {depth}"
        )));
        let mut bars = view()
            .relative()
            .w(px(width))
            .h(px(20.))
            .bg(|| theme().muted)
            .overflow_hidden();
        for s in spans {
            let slow = s.duration_ms > limit;
            let pair = s.vsync.and_then(|id| cycles.get(&id));
            let cause = pair.map_or_else(String::new, |(app, rs)| {
                format!(
                    " · VSync · App {:.2} ms ↔ RenderService {:.2} ms",
                    app.duration_ms, rs.duration_ms
                )
            });
            let label = format!("{} · {:.2} ms{cause}", s.name, s.duration_ms);
            let is_rs = s.render_service;
            let span_window = (s.start_ms, s.start_ms + s.duration_ms.max(1.));
            let bar = button()
                .absolute()
                .left(px(scale * s.start_ms as f32))
                .h(px(20.))
                .w(px((s.duration_ms as f32 * scale).max(2.)))
                .bg(move || {
                    if slow {
                        theme().destructive
                    } else if is_rs {
                        crate::theme::success()
                    } else {
                        theme().ring
                    }
                })
                .tooltip(hint_tooltip(SharedString::from(label.clone())))
                .on_press(move || select(&label))
                .child(
                    text(s.name.clone())
                        .truncate()
                        .text_size(px(11.))
                        .text_color(|| theme().primary_foreground),
                );
            bars = bars.child(with_context_menu(
                bar,
                profile_jump_menu(span_window, window),
            ));
        }
        lanes = lanes.child(bars);
    }
    if matches.next().is_some() {
        lanes = lanes.child(secondary_button(tr("profile_view.more"), || {
            options().update(|s| s.pages += 1)
        }));
    }
    lanes
}

#[test]
fn only_explicitly_correlated_slow_cycles_are_attributed() {
    let app = TraceSpan {
        vsync: Some(5),
        duration_ms: 17.,
        ..Default::default()
    };
    let mut rs = TraceSpan {
        vsync: Some(6),
        render_service: true,
        ..Default::default()
    };
    assert!(pipeline(&[app.clone(), rs.clone()], 16.6).is_empty());
    rs.vsync = Some(5);
    assert!(pipeline(&[app, rs], 16.6).contains_key(&5));
}
