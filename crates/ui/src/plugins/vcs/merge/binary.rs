//! Binary inputs are read-only host previews. Accept uses the Git stage,
//! never pixels, lossy decoding, or a path derived from the preview.
use super::*;
use nsh_core::element::ImageSrc;
use vcs::{BinaryVersion, MergeImage};

fn pattern(w: f32, h: f32, grid: bool) -> Painter {
    let mut p = Painter::new();
    let step = 12f32.max(w.max(h) / 60.);
    if grid {
        p = p.fill_color(color(theme().foreground.opacity(0.45)));
        for i in 0..(w / step).ceil() as usize {
            p = p.fill_rect(i as f32 * step, 0., w.min(1.), h);
        }
        for i in 0..(h / step).ceil() as usize {
            p = p.fill_rect(0., i as f32 * step, w, h.min(1.));
        }
    } else {
        p = p
            .fill_color(color(crate::theme::role("transparency-a")))
            .fill_rect(0., 0., w, h)
            .fill_color(color(crate::theme::role("transparency-b")));
        for y in 0..(h / step).ceil() as usize {
            for x in (y % 2..(w / step).ceil() as usize).step_by(2) {
                p = p.fill_rect(x as f32 * step, y as f32 * step, step, step);
            }
        }
    }
    p
}

fn picture(img: &MergeImage) -> View {
    let zoom = signal(None::<f32>);
    let chess = signal(true);
    let grid = signal(false);
    let room = signal((300., 260.));
    let (width, height) = (img.width as f32, img.height as f32);
    let src = ImageSrc::rgba(img.preview_width, img.preview_height, img.rgba.clone());
    let scale = move || {
        zoom.get().unwrap_or_else(|| {
            let (w, h) = room.get();
            ((w - 20.) / width).min((h - 20.) / height).clamp(0.005, 1.)
        })
    };
    let tools = view()
        .flex_row()
        .items_center()
        .child(icon_button(
            Lucide::LayoutGrid,
            tr("merge_view.chess"),
            move || chess.get(),
            move || chess.update(|v| *v = !*v),
        ))
        .child(icon_button(
            Lucide::SquareDashed,
            tr("merge_view.grid"),
            move || grid.get(),
            move || grid.update(|v| *v = !*v),
        ))
        .child(icon_button(
            Lucide::ZoomIn,
            tr("panels.preview_plus"),
            || false,
            move || zoom.set(Some((scale() * 1.25).min(8.))),
        ))
        .child(icon_button(
            Lucide::ZoomOut,
            tr("panels.preview_minus"),
            || false,
            move || zoom.set(Some((scale() / 1.25).max(0.005))),
        ))
        .child(icon_button(
            Lucide::Scan,
            tr("media.actual"),
            move || zoom.get() == Some(1.),
            move || zoom.set(Some(1.)),
        ))
        .child(icon_button(
            Lucide::Maximize,
            tr("media.fit"),
            move || zoom.get().is_none(),
            move || zoom.set(None),
        ))
        .child(text(move || format!("{:.0}%", 100. * scale())).text_size(px(11.)));
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .child(tools)
        .child(
            text(format!(
                "{}×{} {} · {} {}",
                img.width,
                img.height,
                img.format,
                img.bits,
                nsh_core::t!("merge_view.bpp")
            ))
            .text_size(px(12.))
            .px_2(),
        )
        .child(
            scroll()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .on_layout(move |b: &Bounds<Points>| room.set((b.size.width.0, b.size.height.0)))
                .child(dynamic(move || {
                    let (w, h) = (width * scale(), height * scale());
                    let mut frame = view()
                        .relative()
                        .flex_shrink_0()
                        .overflow_hidden()
                        .w(px(w))
                        .h(px(h));
                    if chess.get() {
                        frame = frame.child(
                            canvas(move || pattern(w, h, false))
                                .absolute()
                                .inset_0()
                                .size_full(),
                        );
                    }
                    frame = frame.child(image(src.clone()).w(px(w)).h(px(h)));
                    if grid.get() {
                        frame = frame.child(
                            canvas(move || pattern(w, h, true))
                                .absolute()
                                .inset_0()
                                .size_full(),
                        );
                    }
                    scroll()
                        .horizontal()
                        .w_full()
                        .h(px(room.get().1.max(h + 20.)))
                        .flex_shrink_0()
                        .child(
                            view()
                                .w(px(room.get().0.max(w + 20.)))
                                .h_full()
                                .flex_shrink_0()
                                .items_center()
                                .justify_center()
                                .child(frame),
                        )
                        .into_element()
                })),
        )
}

fn column(i: usize, label: &'static str, version: Option<&BinaryVersion>) -> AnyElement {
    let mut pane = view()
        .test_id(&format!("merge-binary-{i}"))
        .text_color(|| theme().foreground)
        .size_full()
        .min_w(px(0.))
        .flex_col()
        .gap_1()
        .child(
            text(tr(label))
                .px_2()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD),
        );
    let Some(v) = version else {
        return pane.child(text(tr("vcs.absent")).px_2()).into_element();
    };
    pane = pane.child(
        text(detail(v))
            .text_size(px(11.))
            .text_color(|| theme().muted_foreground)
            .px_2(),
    );
    if let Some(img) = &v.image {
        pane = pane.child(picture(img));
    }
    pane.into_element()
}

pub(super) fn panes(b: &vcs::BinaryConflict) -> View {
    crate::controls::merge::panes([
        column(0, "merge_view.your_version", b.ours.as_ref()),
        column(1, "vcs.base", b.base.as_ref()),
        column(2, "merge_view.incoming", b.theirs.as_ref()),
    ])
}

pub(super) fn detail(v: &BinaryVersion) -> String {
    let time = v
        .timestamp
        .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    format!("{} B · {}  {}", v.bytes, &v.oid[..v.oid.len().min(8)], time)
}
