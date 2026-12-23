//! Shared Profiler time navigation. Trace, CPU, Graphics Profiler and the
//! Simulator Profiler read the same cursor, range, zoom and user flags.
use crate::{
    controls::{button, secondary_button},
    i18n::tr,
};
use nsh_base::theme;
use nsh_core::{
    MouseEvent, PointerEvents, PressEvent, TouchEvent, TouchPhase, WheelEvent, prelude::*,
};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TimeFlag {
    pub id: u64,
    pub time_ms: f64,
}

#[derive(Clone, Default)]
pub(crate) struct TimeView {
    pub range: Option<(f64, f64)>,
    pub zoom: u8,
    pub flags: Vec<TimeFlag>,
    next_flag: u64,
}

#[derive(Clone, Copy, Default)]
struct TimeCursor {
    cursor_ms: Option<f64>,
}

pub(crate) fn state() -> Signal<TimeView> {
    crate::projects::local::<TimeView>()
}

fn cursor_state() -> Signal<TimeCursor> {
    crate::projects::local::<TimeCursor>()
}

pub(crate) fn cursor() -> Option<f64> {
    cursor_state().with(|s| s.cursor_ms)
}

pub(crate) fn set_cursor(time_ms: Option<f64>) {
    let next = time_ms.filter(|v| v.is_finite() && *v >= 0.);
    cursor_state().update(|s| s.cursor_ms = next);
}

pub(crate) fn range() -> Option<(f64, f64)> {
    state().with(|s| s.range)
}

pub(crate) fn set_range(range: Option<(f64, f64)>) {
    let next = range.and_then(|(a, b)| {
        let (a, b) = (a.min(b), a.max(b));
        (a.is_finite() && b.is_finite() && b > a).then_some((a, b))
    });
    state().update(|s| s.range = next);
}

pub(crate) fn clear_range() {
    state().update(|s| s.range = None);
}

pub(crate) fn zoom() -> u8 {
    state().with(|s| s.zoom)
}

pub(crate) fn zoom_in() {
    state().update(|s| s.zoom = (s.zoom + 1).min(6));
}

pub(crate) fn zoom_out() {
    state().update(|s| s.zoom = s.zoom.saturating_sub(1));
}

pub(crate) fn reset_zoom() {
    state().update(|s| s.zoom = 0);
}

pub(crate) fn zoom_by_wheel(delta_y: f32) {
    if delta_y < 0. {
        zoom_in();
    } else if delta_y > 0. {
        zoom_out();
    }
}

pub(crate) fn flags() -> Vec<TimeFlag> {
    state().with(|s| s.flags.clone())
}

pub(crate) fn add_flag() -> Option<u64> {
    let time = cursor().or_else(|| range().map(|(a, b)| (a + b) / 2.))?;
    state().update(|s| {
        s.next_flag = s.next_flag.saturating_add(1);
        s.flags.push(TimeFlag {
            id: s.next_flag,
            time_ms: time,
        });
        if s.flags.len() > 64 {
            s.flags.remove(0);
        }
    });
    Some(state().with(|s| s.next_flag))
}

pub(crate) fn remove_flag(id: u64) {
    state().update(|s| s.flags.retain(|f| f.id != id));
}

pub(crate) fn reset() {
    state().update(|s| {
        s.range = None;
        s.zoom = 0;
        s.flags.clear();
    });
    set_cursor(None);
}

/// Shared time ruler. Hover moves the synchronized cross-lane cursor, dragging
/// selects a checked range, the wheel zooms, and double-click resets zoom.
pub(crate) fn ruler(width: f32, duration_ms: f64) -> impl IntoElement {
    ruler_named(width, duration_ms, "profiler.ruler", "profiler.cursor")
}

pub(crate) fn ruler_named(
    width: f32,
    duration_ms: f64,
    ruler_id: &'static str,
    cursor_id: &'static str,
) -> impl IntoElement {
    let duration = duration_ms.max(1.);
    let width = width.max(1.);
    let drag = signal(None::<(f32, f32)>);
    let range_view = dynamic(move || {
        let committed = state().with(|s| s.range);
        let live = drag.get();
        let selected = live.map(|(a, b)| (a.min(b), a.max(b))).or_else(|| {
            committed.map(|(a, b)| ((a / duration) as f32 * width, (b / duration) as f32 * width))
        });
        let Some((a, b)) = selected else {
            return view().into_element();
        };
        let left = (a / width).clamp(0., 1.);
        let w = ((b - a) / width).clamp(0., 1.);
        view()
            .absolute()
            .top(px(0.))
            .bottom(px(0.))
            .left(relative(left))
            .w(relative(w))
            .bg(|| theme().primary.opacity(0.18))
            .border_l_1()
            .border_r_1()
            .border_color(|| theme().primary)
            .pointer_events(PointerEvents::None)
            .into_element()
    });
    let mut bar = view()
        .test_id(ruler_id)
        .relative()
        .w(px(width))
        .h(px(24.))
        .flex_shrink_0()
        .border_b_1()
        .border_color(|| theme().border)
        .bg(|| theme().muted)
        .on_mouse_move(move |e: &MouseEvent| {
            let x = e.position.x.0.clamp(0., width);
            set_cursor(Some(f64::from(x / width) * duration));
        })
        .on_mouse_leave(|_: &MouseEvent| set_cursor(None))
        .on_wheel(move |e: &WheelEvent| {
            if e.modifiers.ctrl || e.modifiers.cmd {
                zoom_by_wheel(e.delta.points(px(32.)).y.0);
            }
        })
        .on_press(move |e: &PressEvent| {
            if e.clicks == 2 {
                if zoom() == 0 {
                    zoom_in();
                } else {
                    reset_zoom();
                }
            }
        })
        .on_touch(move |event: &TouchEvent| {
            let Some(point) = event.points.iter().find(|p| p.changed) else {
                return;
            };
            let x = point.location.x.0.clamp(0., width);
            match event.phase {
                TouchPhase::Start => drag.set(Some((x, x))),
                TouchPhase::Move => {
                    if let Some((start, _)) = drag.get_untracked() {
                        drag.set(Some((start, x)));
                    }
                }
                TouchPhase::End => {
                    let Some((start, _)) = drag.get_untracked() else {
                        return;
                    };
                    drag.set(None);
                    let (a, b) = (start.min(x), start.max(x));
                    if b - a >= 4. {
                        set_range(Some((
                            f64::from(a / width) * duration,
                            f64::from(b / width) * duration,
                        )));
                    } else {
                        set_cursor(Some(f64::from(x / width) * duration));
                    }
                }
                TouchPhase::Cancel => drag.set(None),
            }
        })
        .child(range_view)
        .child(cursor_readout_named(cursor_id))
        .child(flag_lines(width, duration, None));
    let ticks = 5usize;
    for i in 0..ticks {
        let ratio = i as f32 / (ticks - 1) as f32;
        let ms = duration * f64::from(ratio);
        let left = (width * ratio - if i == ticks - 1 { 42. } else { 0. }).max(0.);
        bar = bar.child(
            text(format!("{ms:.0} ms"))
                .absolute()
                .left(px(left))
                .top(px(2.))
                .text_size(px(10.))
                .text_color(|| theme().muted_foreground)
                .pointer_events(PointerEvents::None),
        );
    }
    bar
}

/// Precise timestamp readout updated by the synchronized cursor.
pub(crate) fn cursor_readout_named(id: &'static str) -> impl IntoElement {
    dynamic(move || {
        let value = cursor();
        let label = match value {
            Some(ms) => format!("{} · {ms:.2} ms", tr("profile_view.cursor")()),
            None => format!("{} · —", tr("profile_view.cursor")()),
        };
        text(label)
            .test_id(id)
            .absolute()
            .right(px(2.))
            .top(px(2.))
            .text_size(px(10.))
            .text_color(|| theme().ring)
            .pointer_events(PointerEvents::None)
            .into_element()
    })
}

fn flag_lines(_width: f32, duration_ms: f64, id: Option<&'static str>) -> impl IntoElement {
    dynamic(move || {
        let flags = flags();
        let mut layer = view();
        for flag in flags {
            if flag.time_ms < 0. || flag.time_ms > duration_ms {
                continue;
            }
            let left = (flag.time_ms / duration_ms) as f32;
            let mut line = view()
                .absolute()
                .top(px(0.))
                .bottom(px(0.))
                .left(relative(left.clamp(0., 1.)))
                .w(px(1.))
                .pointer_events(PointerEvents::None)
                .bg(crate::theme::warning())
                .child(
                    view()
                        .absolute()
                        .top(px(0.))
                        .left(px(0.))
                        .w(px(5.))
                        .h(px(5.))
                        .bg(crate::theme::warning()),
                );
            if let Some(id) = id {
                line = line.test_id(&format!("{id}-{}", flag.id));
            }
            layer = layer.child(line);
        }
        layer.into_element()
    })
}

/// Cross-lane synchronized vertical cursor hairline plus user marker flags.
pub(crate) fn overlay(width: f32, duration_ms: f64, id: &'static str) -> View {
    let duration = duration_ms.max(1.);
    let width = width.max(1.);
    view()
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::None)
        .child(dynamic(move || {
            let Some(ms) = cursor() else {
                return view().into_element();
            };
            let left = (ms / duration).clamp(0., 1.) as f32;
            view()
                .test_id(id)
                .absolute()
                .top(px(0.))
                .bottom(px(0.))
                .left(relative(left))
                .w(px(1.))
                .bg(|| theme().ring.opacity(0.9))
                .into_element()
        }))
        .child(flag_lines(width, duration, None))
}

/// Attach hover tracking to a whole lane stack so every row shares the cursor.
pub(crate) fn track_hover(target: View, width: f32, duration_ms: f64) -> View {
    let width = width.max(1.);
    let duration = duration_ms.max(1.);
    target
        .on_mouse_move(move |e: &MouseEvent| {
            let x = e.position.x.0.clamp(0., width);
            set_cursor(Some(f64::from(x / width) * duration));
        })
        .on_mouse_leave(|_: &MouseEvent| set_cursor(None))
}

/// Add a flag at the synchronized cursor/range and list/remove existing ones.
pub(crate) fn flags_bar() -> impl IntoElement {
    flags_bar_named("profiler")
}

pub(crate) fn flags_bar_named(prefix: &'static str) -> impl IntoElement {
    dynamic(move || {
        let flags = flags();
        let has_time = cursor().is_some() || range().is_some();
        let mut bar = view()
            .test_id(&format!("{prefix}.flags"))
            .w_full()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_1();
        bar = bar.child(
            secondary_button(tr("profile_view.add_flag"), || {
                add_flag();
            })
            .test_id(&format!("{prefix}.add-flag"))
            .disabled(move || !has_time),
        );
        for flag in flags {
            let id = flag.id;
            bar = bar.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_0p5()
                    .rounded(px(3.))
                    .border_1()
                    .border_color(crate::theme::warning)
                    .px_1()
                    .child(
                        button()
                            .test_id(&format!("{prefix}.flag-{id}"))
                            .on_press(move || set_cursor(Some(flag.time_ms)))
                            .child(
                                text(format!(
                                    "{} #{id} · {:.1} ms",
                                    tr("profile_view.flag")(),
                                    flag.time_ms
                                ))
                                .text_size(px(10.5))
                                .text_color(|| theme().foreground),
                            ),
                    )
                    .child(
                        button()
                            .test_id(&format!("{prefix}.remove-flag-{id}"))
                            .accessibility_label(tr("profile_view.remove_flag"))
                            .on_press(move || remove_flag(id))
                            .child(
                                text("×")
                                    .text_size(px(11.))
                                    .text_color(|| theme().muted_foreground),
                            ),
                    ),
            );
        }
        bar.into_element()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Points, Size};
    use nsh_testing::Headless;
    use std::time::Duration;

    #[component]
    fn SharedHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        cleanup(reset);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!(
                    "range={:?}",
                    range().map(|(a, b)| (a.round() as i64, b.round() as i64))
                )
            }))
            .child(text(|| format!("flags={}", flags().len())))
            .child(
                view()
                    .w(px(220.))
                    .child(ruler_named(200., 200., "first.ruler", "first.cursor")),
            )
            .child(view().w(px(220.)).child(ruler_named(
                200.,
                200.,
                "second.ruler",
                "second.cursor",
            )))
            .child(flags_bar_named("test"))
    }

    #[test]
    fn synchronized_cursor_range_and_flags_are_shared_between_views() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SharedHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(Points(520.), Points(420.));
        let mut app = Headless::start(config).expect("time harness");
        app.wait_for("id:first.ruler")?;
        app.wait_for("id:second.ruler")?;
        app.hover("id:first.ruler")?;
        app.wait_for("id:first.cursor")?;
        app.wait_for("id:second.cursor")?;
        app.wait_for("text:/100\\.00 ms/")?;
        let readouts = app
            .screen()
            .texts()
            .into_iter()
            .filter(|text| text.contains("100.00 ms"))
            .count();
        assert!(
            readouts >= 2,
            "both rulers show the shared cursor: {readouts}"
        );
        app.press("id:test.add-flag")?;
        app.wait_for("id:test.flag-1")?;
        app.wait_for("flags=1")?;
        app.drag(
            "id:first.ruler",
            nsh_core::geometry::point(px(40.), px(0.)),
            Default::default(),
        )?;
        app.wait_for("range=Some((100, 140))")?;
        app.press("id:test.flag-1")?;
        app.press("id:test.remove-flag-1")?;
        app.wait_for("flags=0")?;
        app.wait_for_gone("id:test.flag-1", Duration::from_secs(1))?;
        Ok(())
    }
}
