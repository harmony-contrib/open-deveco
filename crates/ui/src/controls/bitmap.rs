//! Shared frame presentation for device mirroring and the SDK preview.
use nsh_core::{element::ImageSrc, prelude::*};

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
        let front = visible.get_untracked();
        if slots[front].with_untracked(|s| s.as_ref() != Some(&next)) {
            busy.set(true);
            slots[1 - front].set(Some(next));
        }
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
