//! Display the latest frame only. Releasing the slot on stop, close or
//! target switch also stops capture and completes any GIF recording.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use nsh_core::{PointerEvents, TouchEvent, TouchPhase, element::ImageSrc};
use open_deveco_core::{DeviceInput, DeviceScreen};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct Frame {
    uri: SharedString,
    size: (u32, u32),
}
impl From<DeviceScreen> for Frame {
    fn from(frame: DeviceScreen) -> Self {
        Self {
            uri: uri(&frame.png).into(),
            size: (frame.width, frame.height),
        }
    }
}
type Slot = Arc<Mutex<Option<Frame>>>;
#[derive(Clone, Default)]
pub(super) struct Mirror {
    slot: Option<Slot>,
    recording: bool,
    current: Option<Frame>,
    version: u64,
}
pub(super) fn uri(bytes: &[u8]) -> String {
    format!("data:image/png;base64,{}", STANDARD.encode(bytes))
}
fn live() -> bool {
    Screen::state().with(|s| s.page.slot.is_some())
}
fn recording() -> bool {
    Screen::state().with(|s| s.page.recording)
}
fn stop() {
    Screen::state().update(|s| {
        s.page.slot = None;
        s.page.recording = false;
    });
}
pub(super) fn poll() {
    let frame = Screen::state().with_untracked(|s| {
        s.page
            .slot
            .as_ref()
            .and_then(|slot| slot.lock().unwrap().take())
    });
    if frame.is_some() {
        Screen::state().update(|s| s.page.current = frame);
    }
}
fn start(path: Option<PathBuf>) {
    if Screen::unavailable() {
        return;
    }
    let device = id();
    let service = app_services().device;
    let toolchain = store::current_toolchain();
    let slot = Slot::default();
    let weak = Arc::downgrade(&slot);
    Screen::state().update(|s| {
        s.page.slot = Some(slot);
        s.page.recording = path.is_some();
        s.page.version += 1;
        s.message.clear();
    });
    let (epoch, version) = Screen::state().with_untracked(|s| (s.epoch, s.page.version));
    background_task(
        move |_| {
            service.configure_toolchain(&toolchain);
            service
                .mirror_device_screen(&device, path.as_deref(), &mut |frame| {
                    let Some(slot) = weak.upgrade() else {
                        return false;
                    };
                    *slot.lock().unwrap() = Some(frame.into());
                    true
                })
                .map_err(|e| e.to_string())?;
            Ok(path)
        },
        move |result| {
            if !Screen::state().with_untracked(|s| s.epoch == epoch && s.page.version == version) {
                if let Err(e) = result {
                    store::set_status_custom(e);
                }
                return;
            }
            stop();
            match result {
                Ok(Some(file)) => Screen::saved(file),
                Ok(None) => {}
                Err(e) => Screen::message(e),
            }
        },
    );
}
fn screenshot() {
    Screen::save_as("screenshot.png".into(), |path| {
        Screen::run(
            move |d, id| {
                let screen = d.save_device_screenshot(id, &path)?;
                Ok((path, Frame::from(screen)))
            },
            |(path, frame)| {
                Screen::saved(path);
                if !live() {
                    Screen::state().update(|s| s.page.current = Some(frame));
                }
            },
        );
    });
}
fn input(action: DeviceInput) {
    if !Screen::unavailable() && live() && Screen::state().with_untracked(|s| s.device == id()) {
        Screen::run(move |d, id| d.send_device_input(id, action), |_| {});
    }
}
pub(super) fn toolbar() -> impl IntoElement {
    row()
        .flex_shrink_0()
        .child(
            secondary_button(
                || {
                    tr(if live() {
                        "device_tools.stop_mirror"
                    } else {
                        "device_tools.start_mirror"
                    })()
                },
                || {
                    if live() { stop() } else { start(None) }
                },
            )
            .test_id("mirror.toggle")
            .disabled(Screen::unavailable),
        )
        .child(
            secondary_button(tr("device_tools.screenshot"), screenshot)
                .disabled(Screen::unavailable),
        )
        .child(
            secondary_button(
                || {
                    tr(if recording() {
                        "device_tools.end_record"
                    } else {
                        "device_tools.record"
                    })()
                },
                || {
                    if recording() {
                        stop()
                    } else {
                        Screen::save_as("recording.gif".into(), |p| start(Some(p)))
                    }
                },
            )
            .disabled(Screen::unavailable),
        )
        .child(
            icon_button(
                Lucide::ArrowLeft,
                tr("device_tools.back"),
                || false,
                || input(DeviceInput::Back),
            )
            .disabled(|| !live() || Screen::unavailable()),
        )
        .child(
            icon_button(
                Lucide::House,
                tr("device_tools.home"),
                || false,
                || input(DeviceInput::Home),
            )
            .disabled(|| !live() || Screen::unavailable()),
        )
}

fn pixel(point: (f32, f32), canvas: (f32, f32), frame: (u32, u32)) -> Option<(u32, u32)> {
    let (width, height) = (frame.0 as f32, frame.1 as f32);
    let scale = (canvas.0 / width).min(canvas.1 / height);
    if scale <= 0. || frame.0 == 0 || frame.1 == 0 {
        return None;
    }
    let x = (point.0 - (canvas.0 - width * scale) / 2.) / scale;
    let y = (point.1 - (canvas.1 - height * scale) / 2.) / scale;
    ((0.0..width).contains(&x) && (0.0..height).contains(&y)).then_some((x as u32, y as u32))
}
pub(super) fn canvas() -> impl IntoElement {
    let bounds = signal((0f32, 0f32));
    let pressed = signal(None::<(u32, u32)>);
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .items_center()
        .justify_center()
        .relative()
        .on_layout(move |b: &Bounds<Points>| bounds.set((b.size.width.0, b.size.height.0)))
        .child(when(
            || Screen::state().with(|s| s.page.current.is_none()),
            || {
                text(tr("device_tools.hint"))
                    .text_size(px(13.))
                    .text_color(|| theme().muted_foreground)
            },
        ))
        .child(when(
            || Screen::state().with(|s| s.page.current.is_some()),
            || {
                crate::controls::bitmap_stream(
                    || {
                        Screen::state().with(|s| {
                            s.page
                                .current
                                .as_ref()
                                .map(|f| ImageSrc::from(f.uri.clone()))
                        })
                    },
                    true,
                )
                .pointer_events(PointerEvents::None)
            },
        ))
        .child(
            view()
                .absolute()
                .inset_0()
                .on_touch(move |event: &TouchEvent| {
                    let Some(frame) =
                        Screen::state().with_untracked(|s| s.page.current.as_ref().map(|f| f.size))
                    else {
                        return;
                    };
                    let Some(p) = event.points.iter().find(|p| p.changed) else {
                        return;
                    };
                    let point = pixel(
                        (p.location.x.0, p.location.y.0),
                        bounds.get_untracked(),
                        frame,
                    );
                    match event.phase {
                        TouchPhase::Start => pressed.set(point),
                        TouchPhase::Move => {}
                        TouchPhase::Cancel => pressed.set(None),
                        TouchPhase::End => {
                            if let (Some(from), Some(to)) = (pressed.get_untracked(), point) {
                                input(if from.0.abs_diff(to.0).max(from.1.abs_diff(to.1)) < 12 {
                                    DeviceInput::Tap(to.0, to.1)
                                } else {
                                    DeviceInput::Swipe { from, to }
                                });
                            }
                            pressed.set(None);
                        }
                    }
                }),
        )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_taps_to_physical_pixels_excluding_letterbox() {
        assert_eq!(
            pixel((250., 250.), (500., 500.), (1080, 2400)),
            Some((540, 1200))
        );
        assert_eq!(pixel((40., 250.), (500., 500.), (1080, 2400)), None);
    }
}
