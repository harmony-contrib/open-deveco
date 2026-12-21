//! Display the latest frame only. Releasing the slot on stop, close or
//! target switch also stops capture and completes any GIF recording.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use nsh_core::{KeyEvent, PointerEvents, TouchEvent, TouchPhase, element::ImageSrc};
use open_deveco_core::{DeviceInput, DeviceKey, DeviceScreen};
use std::sync::{
    Arc, Mutex,
    mpsc::{self, Sender},
};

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
#[derive(Clone)]
struct ScreenshotPreview {
    png: Arc<Vec<u8>>,
    frame: Frame,
}
type Slot = Arc<Mutex<Option<Frame>>>;
#[derive(Clone, Default)]
pub(super) struct Mirror {
    slot: Option<Slot>,
    input_tx: Option<Sender<DeviceInput>>,
    input_error: Option<Arc<Mutex<Option<String>>>>,
    recording: bool,
    current: Option<Frame>,
    screenshot: Option<ScreenshotPreview>,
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
        s.page.input_tx = None;
        s.page.input_error = None;
        s.page.recording = false;
    });
}
pub(super) fn poll() {
    let (frame, err) = Screen::state().with_untracked(|s| {
        let frame = s
            .page
            .slot
            .as_ref()
            .and_then(|slot| slot.lock().unwrap().take());
        let err = s
            .page
            .input_error
            .as_ref()
            .and_then(|e| e.lock().unwrap_or_else(|p| p.into_inner()).take());
        (frame, err)
    });
    if frame.is_some() {
        Screen::state().update(|s| s.page.current = frame);
    }
    if let Some(msg) = err {
        Screen::message(msg);
    }
}
fn start(path: Option<PathBuf>) {
    // A recording destination picker may resolve after mirroring started.
    if Screen::unavailable() || live() {
        return;
    }
    let device = id();
    let service = app_services().device;
    let toolchain = store::current_toolchain();
    let slot = Slot::default();
    let weak = Arc::downgrade(&slot);
    let (tx, rx) = mpsc::channel::<DeviceInput>();
    let input_device = device.clone();
    let input_service = service.clone();
    let input_toolchain = toolchain.clone();
    let errors = Arc::new(Mutex::new(None::<String>));
    let errors_bg = errors.clone();
    if let Err(e) = std::thread::Builder::new()
        .name("device-mirror-input".into())
        .spawn(move || {
            input_service.configure_toolchain(&input_toolchain);
            while let Ok(action) = rx.recv() {
                if let Err(err) = input_service.send_device_input(&input_device, action) {
                    *errors_bg.lock().unwrap_or_else(|e| e.into_inner()) = Some(err.to_string());
                }
            }
        })
    {
        Screen::message(e);
        return;
    }
    Screen::state().update(|s| {
        s.page.slot = Some(slot);
        s.page.input_tx = Some(tx);
        s.page.input_error = Some(errors);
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
    Screen::run(
        |d, id| d.take_screenshot(id),
        |screen| {
            let png = Arc::new(screen.png.clone());
            let frame = Frame::from(screen);
            let live_now = live();
            Screen::state().update(|s| {
                if !live_now {
                    s.page.current = Some(frame.clone());
                }
                s.page.screenshot = Some(ScreenshotPreview { png, frame });
            });
        },
    );
}
fn close_screenshot() {
    Screen::state().update(|s| s.page.screenshot = None);
}
pub(super) fn screenshot_open() -> bool {
    Screen::state().with(|s| s.page.screenshot.is_some())
}
fn copy_screenshot() {
    let Some(uri) =
        Screen::state().with_untracked(|s| s.page.screenshot.as_ref().map(|p| p.frame.uri.clone()))
    else {
        return;
    };
    set_clipboard_image(uri.as_str());
    Screen::message(nsh_core::t!("device_tools.copied_clipboard"));
}
fn save_screenshot() {
    let Some(png) =
        Screen::state().with_untracked(|s| s.page.screenshot.as_ref().map(|p| p.png.clone()))
    else {
        return;
    };
    let epoch = Screen::state().with_untracked(|s| s.epoch);
    Screen::save_as("screenshot.png".into(), move |path| {
        let target = path.clone();
        background_task(
            move |_| std::fs::write(&target, png.as_slice()).map_err(|e| e.to_string()),
            move |result| {
                if Screen::state().with_untracked(|s| s.epoch != epoch) {
                    return;
                }
                match result {
                    Ok(()) => Screen::saved(path),
                    Err(e) => Screen::message(e),
                }
            },
        );
    });
}
fn open_hilog() {
    let device = id();
    if !device.is_empty() {
        store::select_hilog_device(device);
        store::focus_hilog_panel();
    }
}
pub(super) fn screenshot_modal() -> impl IntoElement {
    when(
        || Screen::state().with(|s| s.page.screenshot.is_some()),
        || {
            crate::modals::dismiss_on_escape(close_screenshot);
            let dimensions = move || {
                Screen::state().with(|s| {
                    s.page
                        .screenshot
                        .as_ref()
                        .map(|p| format!("{} × {}", p.frame.size.0, p.frame.size.1))
                        .unwrap_or_default()
                })
            };
            modal_backdrop(
                tr("device_tools.screenshot_preview"),
                modal_shell(560.)
                    .test_id("mirror.screenshot-modal")
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .child(
                                text(tr("device_tools.screenshot_preview"))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(15.)),
                            )
                            .child(
                                text(dimensions)
                                    .text_size(px(12.))
                                    .text_color(|| theme().muted_foreground),
                            ),
                    )
                    .child(
                        view()
                            .w_full()
                            .h(px(360.))
                            .rounded(px(6.))
                            .bg(|| theme().muted)
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .child(crate::controls::bitmap_stream(
                                || {
                                    Screen::state().with(|s| {
                                        s.page
                                            .screenshot
                                            .as_ref()
                                            .map(|p| ImageSrc::from(p.frame.uri.clone()))
                                    })
                                },
                                true,
                            )),
                    )
                    .child(
                        row()
                            .w_full()
                            .justify_end()
                            .child(
                                secondary_button(tr("device_tools.retake"), screenshot)
                                    .test_id("mirror.screenshot-retake")
                                    .disabled(Screen::unavailable),
                            )
                            .child(
                                secondary_button(tr("device_tools.copy_image"), copy_screenshot)
                                    .test_id("mirror.screenshot-copy"),
                            )
                            .child(
                                primary_button(tr("device_tools.save"), save_screenshot)
                                    .test_id("mirror.screenshot-save")
                                    .disabled(Screen::busy),
                            )
                            .child(
                                secondary_button(tr("modals.close"), close_screenshot)
                                    .test_id("mirror.screenshot-close"),
                            ),
                    ),
            )
        },
    )
}
/// Send input through the dedicated FIFO channel without toggling `busy`,
/// so rapid taps and typing never flicker or disable the toolbar buttons.
fn input(action: DeviceInput) {
    if !live() || Screen::state().with_untracked(|s| s.device != id()) {
        return;
    }
    let tx = Screen::state().with_untracked(|s| s.page.input_tx.clone());
    if let Some(tx) = tx {
        let _ = tx.send(action);
    }
}

fn paste_clipboard() {
    if !live() || Screen::state().with_untracked(|s| s.device != id()) {
        return;
    }
    let session = Screen::state().with_untracked(|s| (s.epoch, s.page.version));
    spawn(async move {
        let text = clipboard_text().await;
        if !text.is_empty()
            && Screen::state().with_untracked(|s| (s.epoch, s.page.version) == session)
        {
            input(DeviceInput::Text(text));
        }
    });
}

#[derive(Debug, PartialEq, Eq)]
enum MappedKey {
    Input(DeviceInput),
    Paste,
    None,
}

fn keyboard_action(event: &KeyEvent) -> MappedKey {
    let m = event.modifiers;
    if event.cancelled || event.is_composing || m.alt || m.alt_graph {
        return MappedKey::None;
    }
    map_key_event(&event.key, m.ctrl || m.cmd)
}

fn map_key_event(key: &str, ctrl_or_cmd: bool) -> MappedKey {
    if ctrl_or_cmd {
        return if key.eq_ignore_ascii_case("v") {
            MappedKey::Paste
        } else {
            MappedKey::None
        };
    }
    let device_key = match key {
        "Backspace" => Some(DeviceKey::Backspace),
        "Delete" => Some(DeviceKey::Delete),
        "Enter" | "Return" => Some(DeviceKey::Enter),
        "Tab" => Some(DeviceKey::Tab),
        "Escape" => Some(DeviceKey::Escape),
        " " => Some(DeviceKey::Space),
        "ArrowUp" => Some(DeviceKey::Up),
        "ArrowDown" => Some(DeviceKey::Down),
        "ArrowLeft" => Some(DeviceKey::Left),
        "ArrowRight" => Some(DeviceKey::Right),
        _ => None,
    };
    if let Some(k) = device_key {
        MappedKey::Input(DeviceInput::Key(k))
    } else if key.chars().count() == 1 {
        MappedKey::Input(DeviceInput::Text(key.to_owned()))
    } else {
        MappedKey::None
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
                .test_id("mirror.screenshot")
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
                    } else if !live() {
                        Screen::save_as("recording.gif".into(), |p| start(Some(p)))
                    }
                },
            )
            .test_id("mirror.record")
            .disabled(|| Screen::unavailable() || (live() && !recording())),
        )
        .child(
            icon_button(
                Lucide::ArrowLeft,
                tr("device_tools.back"),
                || false,
                || input(DeviceInput::Back),
            )
            .disabled(|| !live()),
        )
        .child(
            icon_button(
                Lucide::House,
                tr("device_tools.home"),
                || false,
                || input(DeviceInput::Home),
            )
            .disabled(|| !live()),
        )
        .child(
            icon_button(
                Lucide::Layers,
                tr("device_tools.recent"),
                || false,
                || input(DeviceInput::Key(DeviceKey::Recent)),
            )
            .test_id("mirror.recent")
            .disabled(|| !live()),
        )
        .child(
            icon_button(
                Lucide::Power,
                tr("device_tools.power"),
                || false,
                || input(DeviceInput::Key(DeviceKey::Power)),
            )
            .test_id("mirror.power")
            .disabled(|| !live()),
        )
        .child(
            icon_button(
                Lucide::Volume2,
                tr("device_tools.volume_up"),
                || false,
                || input(DeviceInput::Key(DeviceKey::VolumeUp)),
            )
            .test_id("mirror.volume-up")
            .disabled(|| !live()),
        )
        .child(
            icon_button(
                Lucide::Volume1,
                tr("device_tools.volume_down"),
                || false,
                || input(DeviceInput::Key(DeviceKey::VolumeDown)),
            )
            .test_id("mirror.volume-down")
            .disabled(|| !live()),
        )
        .child(
            icon_button(
                Lucide::RotateCw,
                tr("device_tools.rotate"),
                || false,
                || input(DeviceInput::Key(DeviceKey::Rotate)),
            )
            .test_id("mirror.rotate")
            .disabled(|| !live()),
        )
        .child(
            icon_button(
                Lucide::ClipboardPaste,
                tr("device_tools.paste"),
                || false,
                paste_clipboard,
            )
            .test_id("mirror.paste")
            .disabled(|| !live()),
        )
        .child(
            icon_button(
                Lucide::ScanEye,
                tr("device_tools.inspect_ui"),
                || false,
                crate::panels::inspector::inspect_current_device,
            )
            .test_id("mirror.inspect-ui")
            .disabled(|| id().is_empty()),
        )
        .child(
            icon_button(
                Lucide::ScrollText,
                tr("device_tools.open_hilog"),
                || false,
                open_hilog,
            )
            .test_id("mirror.open-hilog")
            .disabled(|| id().is_empty()),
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
    let focus = element_ref();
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
                .test_id("mirror.canvas")
                .absolute()
                .inset_0()
                .focusable(true)
                .element_ref(&focus)
                .focus(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .on_key_down(move |e: &KeyEvent| match keyboard_action(e) {
                    MappedKey::Input(action) => input(action),
                    MappedKey::Paste => paste_clipboard(),
                    MappedKey::None => {}
                })
                .on_touch(move |event: &TouchEvent| {
                    if event.phase == TouchPhase::Start {
                        focus.focus();
                    }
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

    #[component]
    fn ToolbarFixture() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        store::select_device("fixture".into());
        Screen::state().update(|s| {
            s.device = id();
            s.page.slot = Some(Slot::default());
        });
        view()
            .size_full()
            .flex_col()
            .child(toolbar())
            .child(primary_button("Recording session", || {
                Screen::state().update(|s| s.page.recording = true)
            }))
    }

    #[test]
    fn recording_cannot_start_a_second_capture_and_can_always_stop_its_own() -> Result<(), String> {
        let mut ui = nsh_testing::Headless::start(nsh_engine::EngineConfig {
            viewport: nsh_engine::Size::new(px(1300.), px(700.)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ToolbarFixture>())
        })
        .unwrap();
        ui.wait_for("id:mirror.record")?;
        assert!(
            ui.screen()
                .accessibility(Some("id:mirror.record"))?
                .unwrap()
                .disabled
        );
        ui.press("Recording session")?;
        ui.wait_for("Stop Recording")?;
        ui.press("id:mirror.record")?;
        assert!(
            !ui.screen()
                .accessibility(Some("id:mirror.record"))?
                .unwrap()
                .disabled
        );
        assert!(
            ui.screen()
                .accessibility(Some("id:mirror.recent"))?
                .unwrap()
                .disabled
        );
        Ok(())
    }

    #[test]
    fn maps_taps_to_physical_pixels_excluding_letterbox() {
        assert_eq!(
            pixel((250., 250.), (500., 500.), (1080, 2400)),
            Some((540, 1200))
        );
        assert_eq!(pixel((40., 250.), (500., 500.), (1080, 2400)), None);
    }

    #[test]
    fn composing_cancelled_and_alt_keys_never_reach_the_device() {
        let mut event = KeyEvent::default();
        event.key = "v".into();
        event.modifiers.ctrl = true;
        assert_eq!(keyboard_action(&event), MappedKey::Paste);
        event.is_composing = true;
        assert_eq!(keyboard_action(&event), MappedKey::None);
        event.is_composing = false;
        event.modifiers.ctrl = false;
        event.modifiers.alt_graph = true;
        assert_eq!(keyboard_action(&event), MappedKey::None);
        event.modifiers.alt_graph = false;
        event.modifiers.alt = true;
        assert_eq!(keyboard_action(&event), MappedKey::None);
        event.modifiers.alt = false;
        event.cancelled = true;
        assert_eq!(keyboard_action(&event), MappedKey::None);
    }

    #[test]
    fn maps_host_keyboard_events_and_paste_shortcut() {
        assert_eq!(
            map_key_event("Backspace", false),
            MappedKey::Input(DeviceInput::Key(DeviceKey::Backspace))
        );
        assert_eq!(
            map_key_event("Enter", false),
            MappedKey::Input(DeviceInput::Key(DeviceKey::Enter))
        );
        assert_eq!(
            map_key_event("a", false),
            MappedKey::Input(DeviceInput::Text("a".into()))
        );
        assert_eq!(map_key_event("v", true), MappedKey::Paste);
        assert_eq!(map_key_event("c", true), MappedKey::None);
    }
}
