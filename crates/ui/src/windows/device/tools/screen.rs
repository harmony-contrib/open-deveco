//! Keep the latest frame per tab. Switching targets parks the stream.
//! Closing a tab or stopping it releases its slot and finalizes the recording.
use super::*;
use crate::controls::{button, popup_menu};
use base64::{Engine, engine::general_purpose::STANDARD};
use nsh_core::{KeyEvent, PointerEvents, TouchEvent, TouchPhase, element::ImageSrc};
use open_deveco_core::{
    DeviceAppearance, DeviceColorMode, DeviceFoldPosture, DeviceInput, DeviceKey, DeviceScreen,
};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Sender},
    },
    time::Instant,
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
#[derive(Clone, Default)]
struct SavedSession {
    slot: Option<Slot>,
    input_tx: Option<Sender<DeviceInput>>,
    input_error: Option<Arc<Mutex<Option<String>>>>,
    recording: bool,
    current: Option<Frame>,
    version: u64,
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
    tabs: Vec<String>,
    background: BTreeMap<String, SavedSession>,
}
impl Mirror {
    fn release(&mut self) {
        self.slot = None;
        self.input_tx = None;
        self.input_error = None;
        self.recording = false;
    }

    // A recorder can finish on a parked tab, or after a new recording
    // started on the same device. Only the original stream may be released.
    fn finish(&mut self, version: u64) -> bool {
        if self.version == version {
            self.release();
            return true;
        }
        if let Some(tab) = self
            .background
            .values_mut()
            .find(|tab| tab.version == version)
        {
            tab.slot = None;
            tab.input_tx = None;
            tab.input_error = None;
            tab.recording = false;
        }
        false
    }
}
pub(super) fn uri(bytes: &[u8]) -> String {
    format!("data:image/png;base64,{}", STANDARD.encode(bytes))
}
pub(super) fn live() -> bool {
    Screen::state().with(|s| s.page.slot.is_some())
}
fn recording() -> bool {
    Screen::state().with(|s| s.page.recording)
}
fn stop() {
    Screen::state().update(|s| s.page.release());
}
fn ensure_tab(device: &str) {
    if device.is_empty() {
        return;
    }
    Screen::state().update(|s| {
        if !s.page.tabs.iter().any(|t| t == device) {
            s.page.tabs.push(device.to_string());
        }
    });
}
pub(super) fn switch_tab(target: String) {
    if target.is_empty() {
        return;
    }
    Screen::state().update(|s| {
        let prev = s.device.clone();
        if prev != target {
            s.epoch = s.epoch.wrapping_add(1);
            s.busy = false;
            if !prev.is_empty() && (s.page.slot.is_some() || s.page.current.is_some()) {
                s.page.background.insert(
                    prev,
                    SavedSession {
                        slot: s.page.slot.take(),
                        input_tx: s.page.input_tx.take(),
                        input_error: s.page.input_error.take(),
                        recording: s.page.recording,
                        current: s.page.current.take(),
                        version: s.page.version,
                    },
                );
            }
            let restored = s.page.background.remove(&target).unwrap_or_default();
            s.page.slot = restored.slot;
            s.page.input_tx = restored.input_tx;
            s.page.input_error = restored.input_error;
            s.page.recording = restored.recording;
            s.page.current = restored.current;
            s.page.version = restored.version;
            s.page.screenshot = None;
            s.device = target.clone();
            s.pending = None;
            s.message.clear();
        }
        if !s.page.tabs.iter().any(|t| t == &target) {
            s.page.tabs.push(target.clone());
        }
    });
    if id() != target {
        store::select_device(target);
    }
}
fn close_tab(target: String) {
    let next = Screen::state().with_untracked(|s| {
        if s.device == target {
            s.page.tabs.iter().find(|t| **t != target).cloned()
        } else {
            None
        }
    });
    Screen::state().update(|s| {
        s.page.tabs.retain(|t| t != &target);
        s.page.background.remove(&target);
        if s.device == target {
            s.epoch = s.epoch.wrapping_add(1);
            s.busy = false;
            s.pending = None;
            s.page.release();
            s.page.version = 0;
            s.page.current = None;
            s.page.screenshot = None;
            s.device.clear();
        }
    });
    if let Some(next) = next {
        switch_tab(next);
    }
}
pub(super) fn mount_sessions() {
    cleanup(Screen::close);
    let selected = computed(id);
    effect(move || {
        let target = selected.get();
        untracked(|| {
            if !target.is_empty() {
                switch_tab(target);
            }
        });
    });
    untracked(|| {
        if store::devices().is_empty() {
            store::refresh_devices();
        }
    });
}
pub(super) fn tab_strip() -> impl IntoElement {
    let tabs = computed(|| Screen::state().with(|s| (s.device.clone(), s.page.tabs.clone())));
    when(
        move || tabs.with(|(_, list)| !list.is_empty()),
        move || {
            let devices = computed(store::devices);
            row()
                .test_id("mirror.tabs")
                .w_full()
                .px_2()
                .py_0p5()
                .gap_1()
                .bg(|| theme().sidebar)
                .border_b_1()
                .border_color(|| theme().border)
                .child(
                    scroll()
                        .horizontal()
                        .flex_1()
                        .min_w(px(0.))
                        .child(row().gap_1().child(each(
                            move || tabs.get().1,
                            String::clone,
                            move |dev_id, _| {
                                let label = {
                                    let id = dev_id.get_untracked();
                                    devices.with(|list| {
                                        list.iter()
                                            .find(|d| d.id == id)
                                            .map(|d| store::device_label(&d.name, &d.id))
                                            .unwrap_or_else(|| id.into())
                                    })
                                };
                                let tab_id = dev_id.get_untracked();
                                let close_id = tab_id.clone();
                                let close_test_id = format!("mirror.tab-close-{tab_id}");
                                let active =
                                    move || Screen::state().with(|s| s.device == dev_id.get());
                                let is_live = move || {
                                    let cur = dev_id.get();
                                    Screen::state().with(|s| {
                                        if s.device == cur {
                                            s.page.slot.is_some()
                                        } else {
                                            s.page
                                                .background
                                                .get(&cur)
                                                .is_some_and(|bg| bg.slot.is_some())
                                        }
                                    })
                                };
                                row()
                                    .test_id(&format!("mirror.tab-{tab_id}"))
                                    .px_2()
                                    .py_0p5()
                                    .gap_1()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(move || {
                                        if active() {
                                            theme().ring
                                        } else {
                                            theme().border
                                        }
                                    })
                                    .bg(move || {
                                        if active() {
                                            theme().accent
                                        } else {
                                            theme().card
                                        }
                                    })
                                    .child(
                                        button()
                                            .on_press(move || switch_tab(tab_id.clone()))
                                            .flex_row()
                                            .items_center()
                                            .gap_1()
                                            .child(when(is_live, || {
                                                view()
                                                    .w(px(6.))
                                                    .h(px(6.))
                                                    .rounded(px(3.))
                                                    .bg(crate::theme::success)
                                            }))
                                            .child(text(label).text_size(px(12.))),
                                    )
                                    .child(
                                        icon_button(
                                            Lucide::X,
                                            tr("modals.close"),
                                            || false,
                                            move || close_tab(close_id.clone()),
                                        )
                                        .test_id(&close_test_id)
                                        .w(px(18.))
                                        .h(px(18.)),
                                    )
                            },
                        ))),
                )
                .child(config_menu(
                    Lucide::Plus,
                    tr("device_tools.add_mirror"),
                    || px(200.),
                    vec![
                        dynamic(move || {
                            devices
                                .get()
                                .into_iter()
                                .filter(|d| d.state == DeviceState::Online)
                                .map(|d| {
                                    let label = store::device_label(&d.name, &d.id);
                                    let dev = d.id.clone();
                                    menu_action(label, move || switch_tab(dev.clone()))
                                        .into_element()
                                })
                                .collect::<Vec<_>>()
                        })
                        .into_element(),
                    ],
                ))
        },
    )
}
pub(super) fn ensure_live() {
    if !live() && !Screen::unavailable() {
        start(None);
    }
}

pub(super) fn poll() {
    let (active_frame, active_err, bg_frames) = Screen::state().with_untracked(|s| {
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
        let bg: Vec<(String, Frame)> = s
            .page
            .background
            .iter()
            .filter_map(|(id, session)| {
                session
                    .slot
                    .as_ref()
                    .and_then(|slot| slot.lock().unwrap().take())
                    .map(|f| (id.clone(), f))
            })
            .collect();
        (frame, err, bg)
    });
    if active_frame.is_some() || !bg_frames.is_empty() {
        Screen::state().update(|s| {
            if let Some(frame) = active_frame {
                s.page.current = Some(frame);
            }
            for (dev, frame) in bg_frames {
                if let Some(session) = s.page.background.get_mut(&dev) {
                    session.current = Some(frame);
                }
            }
        });
    }
    if let Some(msg) = active_err {
        Screen::message(msg);
    }
}
fn apply_appearance(appearance: DeviceAppearance) {
    Screen::run(
        move |d, id| d.apply_device_appearance(id, appearance),
        |_| Screen::message(nsh_core::t!("device_tools.done")),
    );
}
fn appearance_menu() -> impl IntoElement {
    let items: Vec<AnyElement> = vec![
        text(tr("device_tools.color_mode"))
            .px_2()
            .py_1()
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(|| theme().muted_foreground)
            .into_element(),
        menu_action(tr("device_tools.light"), || {
            apply_appearance(DeviceAppearance {
                color_mode: Some(DeviceColorMode::Light),
                ..Default::default()
            })
        })
        .test_id("mirror.appearance-light")
        .into_element(),
        menu_action(tr("device_tools.dark"), || {
            apply_appearance(DeviceAppearance {
                color_mode: Some(DeviceColorMode::Dark),
                ..Default::default()
            })
        })
        .test_id("mirror.appearance-dark")
        .into_element(),
        text(tr("device_tools.font_scale"))
            .px_2()
            .py_1()
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(|| theme().muted_foreground)
            .into_element(),
        menu_action("0.85×", || {
            apply_appearance(DeviceAppearance {
                font_scale: Some(0.85),
                ..Default::default()
            })
        })
        .test_id("mirror.appearance-scale-085")
        .into_element(),
        menu_action("1.0×", || {
            apply_appearance(DeviceAppearance {
                font_scale: Some(1.0),
                ..Default::default()
            })
        })
        .test_id("mirror.appearance-scale-100")
        .into_element(),
        menu_action("1.15×", || {
            apply_appearance(DeviceAppearance {
                font_scale: Some(1.15),
                ..Default::default()
            })
        })
        .test_id("mirror.appearance-scale-115")
        .into_element(),
        menu_action("1.3×", || {
            apply_appearance(DeviceAppearance {
                font_scale: Some(1.3),
                ..Default::default()
            })
        })
        .test_id("mirror.appearance-scale-130")
        .into_element(),
        text(tr("device_tools.fold_posture"))
            .px_2()
            .py_1()
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(|| theme().muted_foreground)
            .into_element(),
        menu_action(tr("device_tools.unfolded"), || {
            apply_appearance(DeviceAppearance {
                fold_posture: Some(DeviceFoldPosture::Unfolded),
                ..Default::default()
            })
        })
        .test_id("mirror.appearance-fold-unfolded")
        .into_element(),
        menu_action(tr("device_tools.half_folded"), || {
            apply_appearance(DeviceAppearance {
                fold_posture: Some(DeviceFoldPosture::HalfFolded),
                ..Default::default()
            })
        })
        .test_id("mirror.appearance-fold-half")
        .into_element(),
        menu_action(tr("device_tools.folded"), || {
            apply_appearance(DeviceAppearance {
                fold_posture: Some(DeviceFoldPosture::Folded),
                ..Default::default()
            })
        })
        .test_id("mirror.appearance-fold-folded")
        .into_element(),
    ];
    let mut menu = popup_menu().trigger(
        view()
            .test_id("mirror.appearance")
            .disabled(Screen::unavailable)
            .disabled_style(|s| s.opacity(0.45))
            .accessible(true)
            .label(tr("device_tools.appearance"))
            .focusable(true)
            .cursor_pointer()
            .h(px(28.0))
            .px_2()
            .flex_row()
            .items_center()
            .gap_1p5()
            .rounded(move || theme().radius)
            .hover(|s| s.bg(move || theme().accent))
            .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
            .tooltip(hint_tooltip(tr("device_tools.appearance")))
            .child(crate::controls::lucide_icon(
                Lucide::SunMoon,
                15.0,
                move || color(theme().muted_foreground),
            ))
            .child(
                text(tr("device_tools.appearance"))
                    .text_size(px(12.5))
                    .text_color(move || theme().foreground),
            )
            .child(crate::controls::lucide_icon(
                Lucide::ChevronDown,
                12.0,
                move || color(theme().muted_foreground),
            )),
    );
    for item in items {
        menu = menu.child(item);
    }
    menu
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
    ensure_tab(&device);
    static NEXT_STREAM: AtomicU64 = AtomicU64::new(1);
    let version = NEXT_STREAM.fetch_add(1, Ordering::Relaxed);
    Screen::state().update(|s| {
        s.page.slot = Some(slot);
        s.page.input_tx = Some(tx);
        s.page.input_error = Some(errors);
        s.page.recording = path.is_some();
        s.page.version = version;
        s.message.clear();
    });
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
            let mut active = false;
            Screen::state().update(|s| active = s.page.finish(version));
            if !active {
                if let Err(e) = result {
                    store::set_status_custom(e);
                }
                return;
            }
            match result {
                Ok(Some(file)) => Screen::saved(file),
                Ok(None) => {}
                Err(e) => Screen::message(e),
            }
        },
    );
}
pub(super) fn screenshot() {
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
pub(super) fn screenshot_for(target: String) {
    if target.is_empty() {
        return;
    }
    switch_tab(target);
    screenshot();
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
                        Screen::save_as("recording.mp4".into(), |p| start(Some(p)))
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
        .child(appearance_menu())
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
fn gesture(from: (u32, u32), to: (u32, u32), elapsed: Duration) -> DeviceInput {
    if from.0.abs_diff(to.0).max(from.1.abs_diff(to.1)) >= 12 {
        DeviceInput::Swipe { from, to }
    } else if elapsed >= Duration::from_millis(500) {
        DeviceInput::LongPress(to.0, to.1)
    } else {
        DeviceInput::Tap(to.0, to.1)
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Span {
    center: (u32, u32),
    distance: f32,
}

impl Span {
    fn between(a: (u32, u32), b: (u32, u32)) -> Self {
        Self {
            center: (a.0.midpoint(b.0), a.1.midpoint(b.1)),
            distance: (a.0.abs_diff(b.0) as f32).hypot(a.1.abs_diff(b.1) as f32),
        }
    }

    fn finish(self, end: Self) -> Option<DeviceInput> {
        if self.distance < 12. || (end.distance - self.distance).abs() < 12. {
            return None;
        }
        let percent = (100. * end.distance / self.distance)
            .round()
            .clamp(1., 500.) as u16;
        (percent != 100).then_some(DeviceInput::Pinch {
            center: self.center,
            percent,
        })
    }
}

fn wheel((w, h): (u32, u32), delta: f32) -> Option<DeviceInput> {
    if w == 0 || h < 4 || delta == 0. || !delta.is_finite() {
        return None;
    }
    let (top, bottom) = ((w / 2, h / 4), (w / 2, h - h / 4));
    let (from, to) = if delta.is_sign_negative() {
        (bottom, top)
    } else {
        (top, bottom)
    };
    Some(DeviceInput::Swipe { from, to })
}

fn drop_hap(uris: &[String]) {
    if Screen::unavailable()
        || Screen::confirming()
        || Screen::state().with_untracked(|s| s.device != id())
    {
        return;
    }
    if let [uri] = uris
        && let Some(file) = browser::decode_file_uri(uri)
        && file.is_absolute()
        && file
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("hap"))
    {
        Screen::ask(Confirm::Install(file));
    } else {
        Screen::message(nsh_core::t!("device_tools.one_hap"));
    }
}

pub(super) fn canvas() -> impl IntoElement {
    let bounds = signal((0f32, 0f32));
    let pressed = signal(None::<((u32, u32), Instant, (u64, u64))>);
    let pinch = signal(None::<(Span, (u64, u64), (u32, u32))>);
    let last_scroll = signal(None::<Instant>);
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
                .on_file_drop(|e: &nsh_core::element::FileDropEvent| {
                    drop_hap(&e.uris.iter().map(ToString::to_string).collect::<Vec<_>>())
                })
                .on_wheel(move |e: &nsh_core::WheelEvent| {
                    if !live()
                        || last_scroll
                            .get_untracked()
                            .is_some_and(|t| t.elapsed() < Duration::from_millis(240))
                    {
                        return;
                    }
                    let size =
                        Screen::state().with_untracked(|s| s.page.current.as_ref().map(|f| f.size));
                    if let Some(action) = size.and_then(|sz| wheel(sz, e.delta.points(px(32.)).y.0))
                    {
                        last_scroll.set(Some(Instant::now()));
                        input(action);
                    }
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
                    // A second contact consumes the single-finger press even
                    // when the pinch leaves the image or the stream changes.
                    if event.phase == TouchPhase::Cancel || event.points.len() > 2 {
                        pressed.set(None);
                        pinch.set(None);
                        return;
                    }
                    if let [a, b] = event.points.as_slice() {
                        pressed.set(None);
                        let bounds = bounds.get_untracked();
                        let Some((a, b)) = pixel((a.location.x.0, a.location.y.0), bounds, frame)
                            .zip(pixel((b.location.x.0, b.location.y.0), bounds, frame))
                        else {
                            pinch.set(None);
                            return;
                        };
                        let span = Span::between(a, b);
                        let session = Screen::state().with_untracked(|s| (s.epoch, s.page.version));
                        match event.phase {
                            TouchPhase::Start => pinch.set(Some((span, session, frame))),
                            TouchPhase::End => {
                                if let Some((start, saved, size)) = pinch.get_untracked()
                                    && saved == session
                                    && frame == size
                                    && let Some(action) = start.finish(span)
                                {
                                    input(action);
                                }
                                pinch.set(None);
                            }
                            _ => {}
                        }
                        return;
                    }
                    pinch.set(None);
                    let Some(p) = event.points.iter().find(|p| p.changed) else {
                        return;
                    };
                    let point = pixel(
                        (p.location.x.0, p.location.y.0),
                        bounds.get_untracked(),
                        frame,
                    );
                    match event.phase {
                        TouchPhase::Start => pressed.set(point.map(|p| {
                            (
                                p,
                                Instant::now(),
                                Screen::state().with_untracked(|s| (s.epoch, s.page.version)),
                            )
                        })),
                        TouchPhase::Move => {}
                        TouchPhase::Cancel => pressed.set(None),
                        TouchPhase::End => {
                            if let (Some((from, at, session)), Some(to)) =
                                (pressed.get_untracked(), point)
                                && Screen::state().with_untracked(|s| (s.epoch, s.page.version))
                                    == session
                            {
                                input(gesture(from, to, at.elapsed()));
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
    fn finishing_a_background_recording_leaves_the_new_stream_live() {
        let mut mirror = Mirror {
            slot: Some(Slot::default()),
            recording: true,
            version: 3,
            ..Default::default()
        };
        mirror.background.insert(
            "usb-1".into(),
            SavedSession {
                slot: Some(Slot::default()),
                recording: true,
                version: 2,
                ..Default::default()
            },
        );
        assert!(!mirror.finish(1));
        assert!(mirror.background["usb-1"].recording);
        assert!(!mirror.finish(2));
        assert!(mirror.background["usb-1"].slot.is_none());
        assert!(!mirror.background["usb-1"].recording);
        assert!(mirror.recording && mirror.slot.is_some());
        assert!(mirror.finish(3));
        assert!(!mirror.recording && mirror.slot.is_none());
    }

    #[test]
    fn pinch_uses_device_pixels_and_ignores_two_finger_pan_and_jitter() {
        let span = Span::between((100, 600), (300, 600));
        assert_eq!(
            span.finish(Span::between((0, 600), (400, 600))),
            Some(DeviceInput::Pinch {
                center: (200, 600),
                percent: 200
            })
        );
        assert_eq!(
            span.finish(Span::between((150, 600), (250, 600))),
            Some(DeviceInput::Pinch {
                center: (200, 600),
                percent: 50
            })
        );
        assert_eq!(span.finish(Span::between((110, 700), (312, 700))), None);
        assert_eq!(Span::between((0, 0), (0, 0)).finish(span), None);
    }

    #[test]
    fn stationary_long_press_and_wheel_do_not_turn_drags_into_taps() {
        assert_eq!(
            gesture((10, 10), (11, 12), Duration::from_millis(499)),
            DeviceInput::Tap(11, 12)
        );
        assert_eq!(
            gesture((10, 10), (11, 12), Duration::from_millis(500)),
            DeviceInput::LongPress(11, 12)
        );
        assert!(matches!(
            gesture((0, 0), (30, 30), Duration::from_secs(1)),
            DeviceInput::Swipe { .. }
        ));
        assert_eq!(
            wheel((100, 200), -1.),
            Some(DeviceInput::Swipe {
                from: (50, 150),
                to: (50, 50)
            })
        );
        assert!(wheel((0, 0), 10.).is_none());
    }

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
