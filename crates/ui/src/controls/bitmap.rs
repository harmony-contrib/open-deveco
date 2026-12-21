//! Shared frame presentation for device mirroring and the SDK preview.
use nsh_core::{element::ImageSrc, prelude::*};

fn present(
    slots: [Signal<Option<ImageSrc>>; 2],
    visible: Signal<usize>,
    busy: Signal<bool>,
    next: ImageSrc,
) {
    let front = visible.get_untracked();
    if slots[front].with_untracked(|s| s.as_ref() == Some(&next)) {
        return;
    }
    let back = 1 - front;
    if slots[back].with_untracked(|s| s.as_ref() == Some(&next)) {
        // The texture is already resident. Setting the same source would
        // schedule no upload, so no load callback could release the slot.
        visible.set(back);
    } else {
        busy.set(true);
        slots[back].set(Some(next));
    }
}

// GPUI uploads raw frames asynchronously. Keep the last completed texture visible
// and coalesce incoming frames while the other slot is loading.
pub(crate) fn bitmap_stream(
    source: impl Fn() -> Option<ImageSrc> + Copy + 'static,
    contain: bool,
) -> View {
    let slots = [signal(None::<ImageSrc>), signal(None::<ImageSrc>)];
    let visible = signal(0usize);
    let busy = signal(false);
    effect(move || {
        if busy.get() {
            return;
        }
        let Some(next) = source() else {
            return;
        };
        present(slots, visible, busy, next);
    });
    view()
        .absolute()
        .inset_0()
        .children(slots.into_iter().enumerate().map(move |(i, slot)| {
            when(
                move || slot.with(Option::is_some),
                move || {
                    let bitmap = image(move || slot.get().unwrap_or_else(|| ImageSrc::from("")));
                    let bitmap = if contain {
                        bitmap.object_fit(ResizeMode::Contain)
                    } else {
                        bitmap
                    };
                    bitmap
                        .absolute()
                        .inset_0()
                        .w_full()
                        .h_full()
                        .opacity(move || {
                            if visible.get() == i || slots[1 - i].with(Option::is_none) {
                                1.
                            } else {
                                0.01_f32
                            }
                        })
                        .on_load(move |_: &Size<DevicePixels>| {
                            visible.set(i);
                            busy.set(false);
                        })
                        .on_error(move |message: &str| {
                            log::warn!("Frame upload: {message}");
                            visible.set(i);
                            busy.set(false);
                        })
                },
            )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn FrameSequence() -> impl IntoElement {
        let slots = [signal(None), signal(None)];
        let visible = signal(0usize);
        let busy = signal(false);
        for (frame, needs_upload) in [
            ("A", true),
            ("B", true),
            ("A", false),
            ("A", false),
            ("B", false),
            ("C", true),
        ] {
            let next = ImageSrc::from(frame);
            present(slots, visible, busy, next.clone());
            assert_eq!(busy.get_untracked(), needs_upload);
            if needs_upload {
                visible.set(1 - visible.get_untracked());
                busy.set(false);
            }
            assert!(slots[visible.get_untracked()].get_untracked().as_ref() == Some(&next));
        }
        text("finished")
    }

    #[test]
    fn cached_frames_can_swap_without_another_load_event() -> Result<(), String> {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<FrameSequence>(),
        ))
        .unwrap();
        ui.wait_for("finished")
    }
}
