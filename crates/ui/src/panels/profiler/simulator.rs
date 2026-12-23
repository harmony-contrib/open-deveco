//! Bottom Simulator Profiler panel. It follows the target linked by the
//! docked Simulator and shares the global Profiler time ruler and flags.
use super::time;
use crate::{
    controls::{button, primary_icon_button, secondary_button, secondary_icon_button, text_field},
    i18n::{tr, tr_string},
    icons::Lucide,
    store,
};
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::MonitorSample;
use std::time::Duration;

#[derive(Clone, Default)]
struct State {
    bundle: String,
}

fn state() -> Signal<State> {
    crate::projects::local::<State>()
}

fn default_bundle() -> String {
    store::configurations::quality_target().launch.bundle_name
}
fn bundle() -> String {
    let current = state().with(|s| s.bundle.trim().to_owned());
    if current.is_empty() {
        default_bundle()
    } else {
        current
    }
}

type Metric = (
    &'static str,
    &'static str,
    fn(&MonitorSample) -> Option<f64>,
);
const METRICS: [Metric; 5] = [
    ("profile_view.cpu", "%", |s| s.cpu_percent),
    ("panels.profiler_memory", "MiB", |s| s.pss_mib),
    ("profile_view.ark", "MiB", |s| s.ark_mib),
    ("profile_view.fps", "FPS", |s| s.fps),
    ("profile_view.discharge", "mW", |s| s.device_mw),
];

fn header() -> impl IntoElement {
    view()
        .test_id("simulator-profiler.header")
        .w_full()
        .min_h(px(40.))
        .flex_shrink_0()
        .px_2p5()
        .flex_row()
        .items_center()
        .bg(|| theme().sidebar)
        .border_b_1()
        .border_color(|| theme().border)
        .child(crate::panels::panel_title(
            store::BottomTab::SimulatorProfiler,
        ))
        .child(view().flex_1())
        .child(dynamic(|| {
            let (icon, label) = if store::bottom_panel_maximized() {
                (Lucide::Minimize, "terminal.restore")
            } else {
                (Lucide::Maximize, "terminal.maximize")
            };
            crate::controls::icon_button(icon, tr(label), || false, store::toggle_bottom_maximize)
                .tooltip(crate::controls::hint_tooltip(tr(label)))
                .into_element()
        }))
        .child(crate::panels::hide_tool())
}

fn target_summary() -> impl IntoElement {
    dynamic(|| {
        let emulator = store::simulator::linked_emulator();
        let device = store::simulator::linked_device();
        let text_value = match (&emulator, &device) {
            (Some(instance), Some(serial)) => format!(
                "{} · {serial} · {}×{} · {} MiB",
                instance.spec.name,
                instance.spec.width,
                instance.spec.height,
                instance.spec.memory_mb
            ),
            (Some(instance), None) => format!(
                "{} · {}×{} · {} MiB",
                instance.spec.name,
                instance.spec.width,
                instance.spec.height,
                instance.spec.memory_mb
            ),
            (None, Some(serial)) => serial.clone(),
            (None, None) => tr("simulator.no_device")().to_string(),
        };
        let linked = device.is_some();
        view()
            .test_id("simulator-profiler.target")
            .w_full()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                text(text_value)
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(|| theme().foreground),
            )
            .child(
                secondary_button(tr("simulator_profiler.open_simulator"), || {
                    store::dock::ensure_tool(store::RightPanelTab::Simulator);
                })
                .test_id("simulator-profiler.open-simulator"),
            )
            .child(
                secondary_button(tr("simulator_profiler.device_manager"), || {
                    store::open_device_window();
                    crate::windows::device::open_local_manager();
                })
                .test_id("simulator-profiler.open-manager"),
            )
            .when(!linked, |v| {
                v.child(
                    text(tr("simulator_profiler.no_target"))
                        .w_full()
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                )
            })
            .into_element()
    })
}

fn monitor_controls() -> impl IntoElement {
    let starting = || store::simulator::state().with(|s| s.monitor_starting);
    let active = || store::simulator::state().with(|s| s.monitor_active);
    view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(crate::workspace::device_menu(|| px(240.)).into_element())
        .child(
            text_field()
                .test_id("simulator-profiler.bundle")
                .w(px(220.))
                .placeholder(tr_string("panels.profiler_target"))
                .value(bundle)
                .on_change(|v: &str| state().update(|s| s.bundle = v.to_owned()))
                .disabled(move || starting() || active()),
        )
        .child(when(active, || {
            secondary_icon_button(Lucide::Square, tr("panels.profiler_stop"), {
                store::simulator::stop_monitor
            })
            .test_id("simulator-profiler.stop")
        }))
        .child(when(
            move || !active(),
            move || {
                primary_icon_button(Lucide::Activity, tr("profile_view.create"), || {
                    store::simulator::start_monitor(bundle());
                })
                .test_id("simulator-profiler.start")
                .disabled(move || starting() || store::simulator::linked_device().is_none())
            },
        ))
        .child(when(starting, || {
            text(tr("panels.profiler_busy"))
                .test_id("simulator-profiler.starting")
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground)
        }))
        .child(when(
            || store::simulator::state().with(|s| s.monitor_error.is_some()),
            || {
                text(|| {
                    store::simulator::state()
                        .with(|s| s.monitor_error.clone())
                        .unwrap_or_default()
                })
                .test_id("simulator-profiler.error")
                .w_full()
                .text_size(px(11.))
                .text_color(|| theme().destructive)
            },
        ))
}

fn lane(
    index: usize,
    label: &'static str,
    unit: &'static str,
    metric: fn(&MonitorSample) -> Option<f64>,
    samples: &[MonitorSample],
    width: f32,
    duration: f64,
) -> View {
    let points: Vec<(f64, f64)> = samples
        .iter()
        .filter_map(|s| Some((s.time_ms, metric(s)?)))
        .collect();
    let latest = samples
        .last()
        .and_then(metric)
        .map(|v| format!("{v:.2} {unit}"))
        .unwrap_or_else(|| "—".into());
    let max = points.iter().map(|(_, v)| *v).fold(f64::EPSILON, f64::max);
    let mut bars = view()
        .test_id(&format!("simulator-profiler.lane-{index}"))
        .relative()
        .w(px(width))
        .h(px(28.))
        .bg(|| theme().muted)
        .overflow_hidden();
    let count = points.len().min((width / 3.).max(1.) as usize).max(1);
    let chunk = points.len().div_ceil(count).max(1);
    for (i, chunk_points) in points.chunks(chunk).enumerate() {
        let Some(&(time, value)) = chunk_points.iter().max_by(|a, b| a.1.total_cmp(&b.1)) else {
            continue;
        };
        let left = (time / duration).clamp(0., 1.) as f32 * (width - 2.);
        let h = ((value / max) * 26.).clamp(1., 26.) as f32;
        let tip = format!("{} · {time:.0} ms · {value:.2} {unit}", tr(label)());
        bars = bars.child(
            button()
                .test_id(&format!("simulator-profiler.sample-{index}-{i}"))
                .absolute()
                .left(px(left))
                .bottom(px(0.))
                .w(px(2.))
                .h(px(h))
                .bg(move || match index {
                    0 => theme().ring,
                    1 | 2 => crate::theme::success(),
                    3 => crate::theme::warning(),
                    _ => theme().destructive,
                })
                .tooltip(crate::controls::hint_tooltip(SharedString::from(
                    tip.clone(),
                )))
                .on_press(move || time::set_cursor(Some(time))),
        );
    }
    view()
        .w(px(width))
        .flex_col()
        .gap_0p5()
        .child(
            text(format!("{} · {latest}", tr(label)()))
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        )
        .child(bars)
}

fn lanes_panel(width: f32, samples: &[MonitorSample]) -> impl IntoElement {
    let duration = samples.last().map(|s| s.time_ms.max(1.)).unwrap_or(1.);
    let width = width.max(240.) * (1 << time::zoom()) as f32;
    let mut stack = view()
        .test_id("simulator-profiler.lanes")
        .relative()
        .w(px(width))
        .flex_col()
        .gap_1()
        .child(time::ruler_named(
            width,
            duration,
            "simulator-profiler.ruler",
            "simulator-profiler.cursor",
        ));
    for (index, (key, unit, metric)) in METRICS.into_iter().enumerate() {
        stack = stack.child(lane(index, key, unit, metric, samples, width, duration));
    }
    let stack = time::track_hover(stack, width, duration).child(time::overlay(
        width,
        duration,
        "simulator-profiler.hairline",
    ));
    scroll().horizontal().w_full().child(stack)
}

pub(crate) fn panel() -> impl IntoElement {
    let width = signal(360_f32);
    let _sync = set_interval(Duration::from_millis(500), || {
        store::simulator::sync();
        store::simulator::poll_monitor();
    });
    effect(|| {
        let _ = store::simulator::linked_device();
        untracked(|| {
            store::simulator::sync();
            store::simulator::poll_monitor();
        });
    });
    view()
        .test_id("simulator-profiler.panel")
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().card)
        .on_layout(move |bounds: &Bounds<Points>| {
            width.set((bounds.size.width.0 - 24.).max(240.));
        })
        .child(header())
        .child(
            scroll().flex_1().min_h(px(0.)).w_full().child(
                view()
                    .w_full()
                    .min_w(px(0.))
                    .p_3()
                    .flex_col()
                    .gap_2()
                    .child(target_summary())
                    .child(monitor_controls())
                    .child(time::flags_bar_named("simulator-profiler"))
                    .child(dynamic(move || {
                        let Some((t0, t1)) = time::range() else {
                            return view().into_element();
                        };
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                text(format!(
                                    "{}: {t0:.1}–{t1:.1} ms (Δ {:.1} ms)",
                                    tr("panels.profiler_time_window")(),
                                    t1 - t0
                                ))
                                .text_size(px(11.))
                                .text_color(crate::theme::link),
                            )
                            .child(
                                secondary_button(
                                    tr("panels.profiler_clear_window"),
                                    time::clear_range,
                                )
                                .test_id("simulator-profiler.clear-window"),
                            )
                            .into_element()
                    }))
                    .child(dynamic(move || {
                        let samples = store::simulator::state().with(|s| s.monitor_samples.clone());
                        if samples.is_empty() {
                            return view()
                                .test_id("simulator-profiler.empty")
                                .w_full()
                                .min_h(px(110.))
                                .items_center()
                                .justify_center()
                                .flex_col()
                                .gap_1()
                                .child(
                                    text(tr("simulator_profiler.empty_title"))
                                        .text_size(px(12.5))
                                        .text_color(|| theme().foreground),
                                )
                                .child(
                                    text(tr("simulator_profiler.empty_hint"))
                                        .whitespace_normal()
                                        .text_size(px(11.))
                                        .text_color(|| theme().muted_foreground),
                                )
                                .into_element();
                        }
                        lanes_panel(width.get(), &samples).into_element()
                    })),
            ),
        )
}
