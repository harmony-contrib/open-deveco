//! Synchronized power lanes. Keep missing intervals as gaps and select by time
//! so live recording can evict old samples without moving the selected point.
use super::*;
use open_deveco_core::energy::{EnergyAlert, EnergySample};

const ROW: f32 = 40.;
const LANES: [(&str, &str); 6] = [
    ("energy_view.power", "icon-success"),
    ("energy_view.cpu", "link-foreground"),
    ("energy_view.display", "icon-warning"),
    ("energy_view.gpu", "icon-code"),
    ("energy_view.network", "icon-data"),
    ("energy_view.location", "icon-success"),
];
fn values(s: &EnergySample) -> [Option<f64>; 6] {
    [
        s.total_mw,
        s.cpu_mw,
        s.display_mw,
        s.gpu_mw,
        s.network_mw,
        s.location_mw,
    ]
}

fn nearest(samples: &[EnergySample], time: f64) -> usize {
    let n = samples.partition_point(|s| s.time_ms < time);
    if n == 0 {
        return 0;
    }
    if n == samples.len() || time - samples[n - 1].time_ms <= samples[n].time_ms - time {
        n - 1
    } else {
        n
    }
}

fn choose(time: Option<f64>) {
    options().update(|s| s.energy_time = time);
}
fn amount(mw: Option<f64>, unit: &str) -> String {
    mw.map_or_else(|| "—".into(), |v| format!("{v:.2} {unit}"))
}

fn paint(samples: &[EnergySample], width: f32, duration: f64, index: usize) -> Painter {
    let x = |s: &EnergySample| ((s.time_ms / duration) as f32 * width).clamp(0., width - 2.);
    let mut painter = Painter::new();
    for (lane, (_, tint)) in LANES.iter().copied().enumerate() {
        let base = ROW * (lane + 1) as f32;
        painter = painter
            .fill_color(color(theme().border))
            .fill_rect(0., base - 1., width, 1.);
        let max = samples
            .iter()
            .filter_map(|s| values(s)[lane])
            .fold(0., f64::max);
        let tint = color(crate::theme::role(tint));
        painter = painter.stroke_color(tint).line_width(1.6).begin_path();
        let mut connected = false;
        for s in samples {
            let Some(mw) = values(s)[lane] else {
                connected = false;
                continue;
            };
            let y = base - 4. - (ROW - 9.) * (mw / max.max(f64::EPSILON)) as f32;
            let left = x(s);
            painter = if connected {
                painter.line_to(left, y)
            } else {
                painter.move_to(left, y).line_to(left + 1.5, y)
            };
            connected = true;
        }
        painter = painter.stroke();
        if let Some(mw) = values(&samples[index])[lane] {
            let y = base - 4. - (ROW - 9.) * (mw / max.max(f64::EPSILON)) as f32;
            painter = painter
                .fill_color(tint)
                .fill_rect(x(&samples[index]) - 2., y - 2., 5., 5.);
        }
    }
    let height = ROW * LANES.len() as f32;
    for s in samples.iter().filter(|s| !s.alerts.is_empty()) {
        painter = painter
            .fill_color(color(theme().destructive).opacity(0.28))
            .fill_rect(x(s), 0., 2., height)
            .fill_color(color(theme().destructive))
            .fill_rect((x(s) - 2.).max(0.), 0., 5., 5.);
    }
    painter
        .fill_color(color(theme().foreground).opacity(0.7))
        .fill_rect(x(&samples[index]), 0., 1., height)
}

fn marker(alert: EnergyAlert, s: &EnergySample) -> String {
    let (key, interval) = match alert {
        EnergyAlert::BackgroundLock => ("energy_view.lock", s.background_lock_ms),
        EnergyAlert::FrequentTimer => ("energy_view.timer", s.timer_interval_ms),
        EnergyAlert::FrequentLocation => ("energy_view.wake", s.location_interval_ms),
    };
    let label = tr_string(key)();
    interval.map_or(label.clone(), |ms| format!("{label} · {ms} ms"))
}

pub(super) fn panel(report: Arc<ProfileReport>, width: f32, at: Option<f64>) -> View {
    let mut root = view().w_full().min_w(px(0.)).flex_col().gap_1p5();
    let samples = &report.energy;
    let Some(last) = samples.last() else {
        return root.child(caption(tr_string("energy_view.waiting")()));
    };
    let duration = last.time_ms.max(report.duration_ms as f64).max(1.);
    let index = nearest(samples, at.unwrap_or(last.time_ms));
    let selected = &samples[index];
    let summary = format!(
        "{:.0} ms   ·   {}  {}   ·   CPU  {}",
        selected.time_ms,
        tr("energy_view.total")(),
        amount(selected.discharge_mwh, "mWh"),
        selected
            .cpu_frequency_khz
            .map_or_else(|| "—".into(), |v| format!("{:.1} MHz", v as f64 / 1000.))
    );
    let previous = index.checked_sub(1).map(|n| samples[n].time_ms);
    let next = samples.get(index + 1).map(|s| s.time_ms);
    let mut header = view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(
            secondary_button("‹", move || choose(previous))
                .disabled(move || previous.is_none())
                .accessibility_label(tr("energy_view.prev"))
                .test_id("energy-prev"),
        )
        .child(
            secondary_button("›", move || choose(next))
                .disabled(move || next.is_none())
                .accessibility_label(tr("energy_view.next"))
                .test_id("energy-next"),
        )
        .child(scope_chip(
            tr("energy_view.latest"),
            move || at.is_none(),
            || choose(None),
        ));
    let next_alert = samples[index + 1..]
        .iter()
        .chain(samples[..index].iter())
        .find(|s| !s.alerts.is_empty())
        .map(|s| s.time_ms);
    if let Some(time) = next_alert {
        header = header.child(
            secondary_button(tr("energy_view.next_alert"), move || choose(Some(time)))
                .test_id("energy-next-alert"),
        );
    }
    root = root.child(header).child(caption(summary));
    let mut labels = view().flex_col().w(px(112.)).flex_shrink_0().pt(px(18.));
    for ((key, tint), mw) in LANES.into_iter().zip(values(selected)) {
        labels = labels.child(
            view()
                .flex_col()
                .h(px(ROW))
                .justify_center()
                .child(
                    text(tr(key))
                        .text_size(px(11.))
                        .truncate()
                        .text_color(move || crate::theme::role(tint)),
                )
                .child(
                    text(amount(mw, "mW"))
                        .truncate()
                        .text_size(px(11.))
                        .text_color(|| theme().foreground),
                ),
        );
    }
    let width = (width - 112.).clamp(280., 16384.);
    let click = report.clone();
    let drawing = report.clone();
    let plot = view()
        .test_id("energy-plot")
        .relative()
        .w(px(width))
        .h(px(ROW * LANES.len() as f32))
        .focusable(true)
        .accessible(true)
        .label(tr("energy_view.title"))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .on_key_down(move |e: &KeyEvent| match e.key.as_str() {
            "ArrowLeft" if previous.is_some() => choose(previous),
            "ArrowRight" if next.is_some() => choose(next),
            "End" => choose(None),
            _ => {}
        })
        .child(
            canvas(move || paint(&drawing.energy, width, duration, index))
                .absolute()
                .inset_0(),
        )
        .child(
            view()
                .absolute()
                .inset_0()
                .on_mouse_up(move |e: &MouseEvent| {
                    let time = f64::from((e.position.x.0 / width).clamp(0., 1.)) * duration;
                    choose(Some(click.energy[nearest(&click.energy, time)].time_ms))
                }),
        );
    root = root.child(
        view()
            .w_full()
            .min_w(px(0.))
            .flex_row()
            .child(labels)
            .child(
                scroll().horizontal().min_w(px(0.)).flex_1().child(
                    view()
                        .w(px(width))
                        .flex_shrink_0()
                        .flex_col()
                        .child(ruler(width, duration))
                        .child(plot),
                ),
            ),
    );
    for &alert in &selected.alerts {
        root = root.child(
            text(marker(alert, selected))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().destructive),
        );
    }
    root.child(caption(tr_string("energy_view.scope")()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[component]
    fn EnergyHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let report = ProfileReport {
            kind: Some(Kind::Energy),
            duration_ms: 1400,
            energy: vec![
                EnergySample {
                    time_ms: 0.,
                    background_lock_ms: Some(8100),
                    alerts: vec![EnergyAlert::BackgroundLock],
                    ..Default::default()
                },
                EnergySample {
                    time_ms: 1400.,
                    gpu_mw: Some(5.),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        super::super::report(Arc::new(report), Kind::Energy)
    }
    #[test]
    fn select_alert_and_return_to_latest_without_total_readings() -> Result<(), String> {
        use nsh_engine::{EngineConfig, Points, Root, Size};
        let mut app = nsh_testing::Headless::start(EngineConfig {
            viewport: Size::new(Points(680.), Points(650.)),
            ..EngineConfig::new(Root::of::<EnergyHarness>())
        })
        .unwrap();
        app.wait_for("5.00 mW")?;
        app.press("id:energy-next-alert")?;
        app.wait_for("Background lock held too long · 8100 ms")?;
        app.press("id:energy-next")?;
        app.wait_for("5.00 mW")
    }
}
