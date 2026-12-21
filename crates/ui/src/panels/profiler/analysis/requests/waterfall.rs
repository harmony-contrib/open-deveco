//! A request row and its timing tab share colors and the same relative scale.
use super::*;
use open_deveco_core::{NetworkPhase, NetworkPhaseKind as Kind};

pub(super) const WIDTH: f32 = 112.;

fn label(kind: Kind) -> &'static str {
    match kind {
        Kind::Queue => "net_capture.queue",
        Kind::Dns => "net_capture.dns",
        Kind::Connect => "net_capture.connect",
        Kind::Tls => "net_capture.tls",
        Kind::Send => "net_capture.send",
        Kind::Wait => "net_capture.wait",
        Kind::Download => "net_capture.download",
    }
}

fn color(kind: Kind) -> AdaptiveColor {
    match kind {
        Kind::Queue => theme().muted_foreground,
        Kind::Dns => crate::theme::role("icon-data"),
        Kind::Connect => crate::theme::role("icon-code"),
        Kind::Tls => crate::theme::success(),
        Kind::Send => crate::theme::warning(),
        Kind::Wait => theme().ring,
        Kind::Download => crate::theme::link(),
    }
}

fn segment(
    offset: u64,
    duration: u64,
    total: u64,
    fill: impl Fn() -> AdaptiveColor + 'static,
) -> View {
    let scale = total.max(1) as f32;
    view()
        .absolute()
        .h_full()
        .left(relative((offset as f32 / scale).clamp(0., 0.98)))
        .w(relative((duration as f32 / scale).min(1.)))
        .min_w(px(2.))
        .bg(fill)
}

fn track() -> View {
    view()
        .h(px(9.))
        .rounded(px(2.))
        .overflow_hidden()
        .bg(|| theme().muted)
}

pub(super) fn summary(item: &Entry, first: u64, total: u64) -> View {
    let mut bar = track().w(px(WIDTH)).flex_shrink_0();
    let offset = item.start_ms.saturating_sub(first);
    if item.phases.is_empty() || failed(item) {
        let bad = failed(item);
        bar = bar.child(segment(offset, item.duration_ms, total, move || {
            if bad {
                theme().destructive
            } else {
                theme().ring
            }
        }));
    } else {
        for phase in &item.phases {
            let kind = phase.kind;
            bar = bar.child(segment(
                offset.saturating_add(phase.offset_ms),
                phase.duration_ms,
                total,
                move || color(kind),
            ));
        }
    }
    bar
}

fn phase_row(p: &NetworkPhase, total: u64) -> View {
    let kind = p.kind;
    view()
        .w_full()
        .h(px(21.))
        .flex_row()
        .gap_1()
        .items_center()
        .child(
            text(tr(label(kind)))
                .w(px(104.))
                .text_size(px(11.))
                .truncate(),
        )
        .child(track().flex_1().min_w(px(0.)).child(segment(
            p.offset_ms,
            p.duration_ms,
            total,
            move || color(kind),
        )))
        .child(
            text(format!("{} ms", p.duration_ms))
                .text_size(px(11.))
                .w(px(66.))
                .truncate(),
        )
}

pub(super) fn detail() -> impl IntoElement {
    dynamic(|| {
        let mut rows = view().w_full().flex_col();
        if let Some(e) = session().with(|s| s.selected.clone()) {
            if e.phases.is_empty() {
                return rows.child(
                    text(tr("net_capture.unavailable"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                );
            }
            for phase in &e.phases {
                rows = rows.child(phase_row(phase, e.duration_ms));
            }
        }
        rows
    })
}
