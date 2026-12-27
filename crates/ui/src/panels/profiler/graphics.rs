//! Standalone Graphics Profiler tool window: captured frame stream, Render
//! Pass / Draw Call tree, GPU counter bars and Texture/Shader/Framebuffer
//! inspector. All protocol parsing stays in `open-deveco-profiler`.
use super::time;
use crate::{
    controls::{
        button, hint_tooltip, icon_button, lucide_icon, option_checkbox, primary_icon_button,
        scope_chip, secondary_button, secondary_icon_button, text_field, tool_title,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store::{self, SettingsPage},
};
use nsh_base::theme;
use nsh_core::{PointerEvents, element::ImageSrc, prelude::*};
use open_deveco_core::{GraphicsCounterKind, GraphicsFrameCapture, GraphicsResourceKind, UiRect};
use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum OverlayMode {
    #[default]
    None,
    Bounds,
    Overdraw,
}

#[derive(Clone, Default)]
struct State {
    bundle: String,
    frames: Vec<Arc<GraphicsFrameCapture>>,
    selected: usize,
    pass: Option<usize>,
    draw: Option<(usize, usize)>,
    resource_kind: Option<GraphicsResourceKind>,
    resource: Option<usize>,
    overlay: OverlayMode,
    zoom: u8,
    collapsed: BTreeSet<usize>,
    busy: bool,
    launching: bool,
    cancel: Option<Arc<AtomicBool>>,
    error: Option<SharedString>,
    status: Option<SharedString>,
}

fn state() -> Signal<State> {
    crate::projects::local::<State>()
}
fn device() -> Option<String> {
    store::selected_online_device()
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
fn message(value: impl Into<SharedString>) {
    state().update(|s| {
        s.error = None;
        s.status = Some(value.into());
    });
}
fn error(value: impl Into<SharedString>) {
    state().update(|s| {
        s.status = None;
        s.error = Some(value.into());
    });
}
fn busy() -> bool {
    state().with(|s| s.busy || s.launching)
}

fn launch_app() {
    if busy() {
        return;
    }
    let Some(id) = device() else {
        error(tr("graphics_profiler.no_device")());
        return;
    };
    let name = bundle();
    if name.trim().is_empty() {
        error(tr("graphics_profiler.no_bundle")());
        return;
    }
    let mut launch = store::configurations::quality_target().launch;
    launch.device_id = id;
    launch.bundle_name = name;
    let services = app_services();
    let tools = store::current_toolchain();
    state().update(|s| {
        s.launching = true;
        s.error = None;
        s.status = None;
    });
    crate::plugins::background_task(
        move |_| {
            services.device.configure_toolchain(&tools);
            services
                .device
                .launch_ability(&launch)
                .map_err(|e| e.to_string())
        },
        move |outcome| {
            state().update(|s| s.launching = false);
            match outcome {
                Ok(_) => message(tr("graphics_profiler.launched")()),
                Err(e) => error(e),
            }
        },
    );
}

fn capture() {
    if busy() {
        return;
    }
    let Some(id) = device() else {
        error(tr("graphics_profiler.no_device")());
        return;
    };
    let name = bundle();
    if name.trim().is_empty() {
        error(tr("graphics_profiler.no_bundle")());
        return;
    }
    let settings = store::preferences().developer_tools.graphics_profiler;
    if let Err(key) = settings.validate() {
        error(tr(key)());
        return;
    }
    let token = Arc::new(AtomicBool::new(false));
    let worker_token = token.clone();
    let services = app_services();
    state().update(|s| {
        s.busy = true;
        s.cancel = Some(token);
        s.error = None;
        s.status = Some(tr("graphics_profiler.capturing")());
    });
    crate::plugins::background_task(
        move |_| {
            services
                .profiler
                .capture_graphics_profiler(&id, &name, &settings, &worker_token)
                .map_err(|e| e.to_string())
        },
        move |outcome| {
            let cancelled = state().with(|s| {
                s.cancel
                    .as_ref()
                    .is_some_and(|token| token.load(Ordering::Acquire))
            });
            state().update(|s| {
                s.busy = false;
                s.cancel = None;
                if cancelled {
                    s.error = None;
                    s.status = Some(tr("graphics_profiler.cancelled")());
                    return;
                }
                match outcome {
                    Ok(frames) if !frames.is_empty() => {
                        let added = frames.len();
                        for frame in frames {
                            s.frames.push(Arc::new(frame));
                        }
                        s.selected = s.frames.len() - 1;
                        s.pass = None;
                        s.draw = None;
                        s.resource = None;
                        s.error = None;
                        s.status = Some(
                            tr("graphics_profiler.captured")()
                                .replace("%{count}", &added.to_string())
                                .into(),
                        );
                    }
                    Ok(_) => {
                        s.status = None;
                        s.error = Some(tr("graphics_profiler.no_frames")());
                    }
                    Err(e) => {
                        s.status = None;
                        s.error = Some(e.into());
                    }
                }
            });
        },
    );
}

fn cancel_capture() {
    state().with_untracked(|s| {
        if let Some(token) = &s.cancel {
            token.store(true, Ordering::Release);
        }
    });
}

fn clear_frames() {
    state().update(|s| {
        s.frames.clear();
        s.selected = 0;
        s.pass = None;
        s.draw = None;
        s.resource = None;
        s.error = None;
        s.status = None;
    });
}

fn open_settings() {
    store::select_settings_page(SettingsPage::GraphicsProfiler);
}

fn header() -> impl IntoElement {
    let tab = store::RightPanelTab::GraphicsProfiler;
    crate::panels::on_header_double_click(
        view()
            .w_full()
            .h(move || px(crate::theme::display::dock_header_height()))
            .flex_shrink_0()
            .bg(|| theme().sidebar)
            .px_2()
            .flex_row()
            .items_center()
            .border_b_1()
            .border_color(|| theme().border),
    )
    .child(tool_title(tab.icon(), tr(tab.i18n_key())).flex_1())
    .child(
        icon_button(
            Lucide::Settings,
            tr("graphics_profiler.settings"),
            || false,
            open_settings,
        )
        .test_id("graphics-profiler.settings"),
    )
    .child(
        icon_button(
            Lucide::Minus,
            tr("explorer.hide_right_panel"),
            || false,
            store::toggle_right_panel,
        )
        .test_id("graphics-profiler.close"),
    )
}

fn toolbar() -> impl IntoElement {
    let settings = store::preferences().developer_tools.graphics_profiler;
    let scope = match settings.scope {
        open_deveco_core::GraphicsCaptureScope::NextPresent => "graphics_profiler.scope_next",
        open_deveco_core::GraphicsCaptureScope::RelatedPresents => {
            "graphics_profiler.scope_related"
        }
    };
    let summary = format!(
        "{}: {} · {}: {}",
        tr("graphics_profiler.scope")(),
        tr(scope)(),
        tr("graphics_profiler.count")(),
        settings.effective_count()
    );
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            view()
                .w_full()
                .flex_row()
                .gap_1()
                .items_center()
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .border_1()
                        .border_color(|| theme().input)
                        .rounded(px(4.))
                        .child(crate::workspace::device_menu(|| px(240.))),
                )
                .child(
                    text_field()
                        .test_id("graphics-profiler.bundle")
                        .flex_1()
                        .min_w(px(110.))
                        .placeholder(tr_string("graphics_profiler.bundle"))
                        .value(bundle)
                        .on_change(|v: &str| state().update(|s| s.bundle = v.to_owned()))
                        .disabled(busy),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(
                    secondary_icon_button(Lucide::Play, tr("graphics_profiler.launch"), launch_app)
                        .test_id("graphics-profiler.launch")
                        .disabled(|| busy() || device().is_none()),
                )
                .child(
                    primary_icon_button(Lucide::Camera, tr("graphics_profiler.capture"), capture)
                        .test_id("graphics-profiler.capture")
                        .disabled(|| busy() || device().is_none()),
                )
                .child(when(
                    || state().with(|s| s.busy),
                    || {
                        secondary_icon_button(Lucide::X, tr("modals.cancel"), cancel_capture)
                            .test_id("graphics-profiler.cancel")
                    },
                ))
                .child(
                    text(summary)
                        .test_id("graphics-profiler.settings-summary")
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .child(
                    view()
                        .test_id("graphics-profiler.ref-all")
                        .child(option_checkbox(
                            "graphics_profiler.ref_all",
                            || {
                                store::preferences()
                                    .developer_tools
                                    .graphics_profiler
                                    .ref_all_resources
                            },
                            |on| {
                                store::quick_preference(|p| {
                                    p.developer_tools.graphics_profiler.ref_all_resources = on
                                })
                            },
                        )),
                )
                .child(
                    view()
                        .test_id("graphics-profiler.verify")
                        .child(option_checkbox(
                            "graphics_profiler.verify",
                            || {
                                store::preferences()
                                    .developer_tools
                                    .graphics_profiler
                                    .verify_buffer_access
                            },
                            |on| {
                                store::quick_preference(|p| {
                                    p.developer_tools.graphics_profiler.verify_buffer_access = on
                                })
                            },
                        )),
                ),
        )
        .child(when(
            || device().is_none(),
            || {
                text(tr("graphics_profiler.no_device"))
                    .test_id("graphics-profiler.no-device")
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground)
            },
        ))
}

fn frames_strip() -> impl IntoElement {
    dynamic(|| {
        let (frames, selected) = state().with(|s| (s.frames.clone(), s.selected));
        if frames.is_empty() {
            return view().into_element();
        }
        let mut strip = view()
            .test_id("graphics-profiler.frames")
            .w_full()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                text(tr("graphics_profiler.captured_frames"))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(|| theme().foreground),
            );
        for (index, frame) in frames.iter().enumerate() {
            let label = format!(
                "#{} · {}",
                index + 1,
                frame
                    .frame_time_ms
                    .map(|ms| format!("{ms:.2} ms"))
                    .or_else(|| {
                        (!frame.layout_only).then(|| {
                            format!(
                                "{} {}",
                                tr("graphics_profiler.passes")(),
                                frame.render_passes.len()
                            )
                        })
                    })
                    .unwrap_or_else(|| tr("graphics_profiler.layout")().to_string())
            );
            let active = selected == index;
            strip = strip.child(
                button()
                    .test_id(&format!("graphics-profiler.frame-{index}"))
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .px_1p5()
                    .h(px(24.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(move || {
                        if active {
                            theme().primary
                        } else {
                            theme().border
                        }
                    })
                    .bg(move || if active { theme().accent } else { theme().card })
                    .on_press(move || {
                        state().update(|s| {
                            s.selected = index;
                            s.pass = None;
                            s.draw = None;
                            s.resource = None;
                        })
                    })
                    .child(
                        text(label)
                            .text_size(px(11.))
                            .text_color(|| theme().foreground),
                    ),
            );
        }
        strip = strip.child(
            secondary_icon_button(
                Lucide::Trash,
                tr("graphics_profiler.clear_frames"),
                clear_frames,
            )
            .test_id("graphics-profiler.clear-frames"),
        );
        strip.into_element()
    })
}

fn level_color(n: u8) -> AdaptiveColor {
    match n {
        1 => theme().ring,
        2 => crate::theme::success(),
        3 => crate::theme::warning(),
        _ => theme().destructive,
    }
}

fn rect_overlay(
    rect: UiRect,
    width: u32,
    height: u32,
    boundary: bool,
    active: bool,
) -> impl IntoElement {
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    view()
        .absolute()
        .left(relative((rect.left as f32 / w).clamp(0., 1.)))
        .top(relative((rect.top as f32 / h).clamp(0., 1.)))
        .w(relative((rect.width() as f32 / w).clamp(0., 1.)))
        .h(relative((rect.height() as f32 / h).clamp(0., 1.)))
        .when(boundary, |v| {
            v.border_1().border_color(|| theme().ring.opacity(0.5))
        })
        .when(active, |v| v.border_2().border_color(|| theme().primary))
        .pointer_events(PointerEvents::None)
}

fn canvas(frame: &GraphicsFrameCapture, width: f32) -> impl IntoElement {
    let snapshot = &frame.snapshot;
    let (w, h) = (snapshot.screen_width.max(1), snapshot.screen_height.max(1));
    let zoom = state().with(|s| s.zoom);
    let overlay = state().with(|s| s.overlay);
    let pass = state().with(|s| s.pass);
    let draw = state().with(|s| s.draw);
    let resource = state().with(|s| s.resource);
    let base = (width.max(160.) / w as f32).min(260. / h as f32);
    let scale = (base * (1. + f32::from(zoom) * 0.5)).max(0.05);
    let selected_pass = pass.and_then(|i| frame.render_passes.get(i));
    let selected_draw = draw.and_then(|(p, d)| {
        frame
            .render_passes
            .get(p)
            .and_then(|pass| pass.draw_calls.get(d))
    });
    let selected_resource = resource.and_then(|i| frame.resources.get(i));
    let mut viewport = view()
        .test_id("graphics-profiler.canvas")
        .relative()
        .w(px(w as f32 * scale))
        .h(px(h as f32 * scale))
        .bg(|| theme().background)
        .overflow_hidden();
    if let Some(png) = snapshot.screenshot_png.as_deref() {
        let uri = SharedString::from(crate::panels::inspector::screenshot_data_uri(png));
        viewport = viewport.child(
            image(ImageSrc::from(uri))
                .absolute()
                .inset_0()
                .w_full()
                .h_full()
                .object_fit(ResizeMode::Contain)
                .pointer_events(PointerEvents::None),
        );
    } else {
        viewport = viewport.child(
            view()
                .absolute()
                .inset_0()
                .items_center()
                .justify_center()
                .child(
                    text(tr("graphics_profiler.no_image"))
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                ),
        );
    }
    if overlay == OverlayMode::Overdraw {
        let count = draw
            .and_then(|(p, d)| {
                frame
                    .render_passes
                    .iter()
                    .take(p)
                    .map(|pass| pass.draw_calls.len())
                    .sum::<usize>()
                    .checked_add(d + 1)
            })
            .unwrap_or(frame.steps.len());
        for region in app_services().profiler.overdraw(frame, count) {
            viewport = viewport.child(
                view()
                    .absolute()
                    .left(relative(region.rect.left as f32 / w as f32))
                    .top(relative(region.rect.top as f32 / h as f32))
                    .w(relative(region.rect.width() as f32 / w as f32))
                    .h(relative(region.rect.height() as f32 / h as f32))
                    .bg(move || color(level_color(region.layers)).opacity(0.38))
                    .pointer_events(PointerEvents::None),
            );
        }
    } else if overlay == OverlayMode::Bounds {
        for (p, pass) in frame.render_passes.iter().enumerate() {
            for (d, call) in pass.draw_calls.iter().enumerate().take(512) {
                if let Some(rect) = call.rect {
                    viewport = viewport.child(rect_overlay(rect, w, h, true, draw == Some((p, d))));
                }
            }
        }
    }
    if let Some(rect) = selected_draw.and_then(|call| call.rect) {
        viewport = viewport.child(rect_overlay(rect, w, h, false, true));
    } else if let Some(rect) = selected_pass.and_then(|p| p.rect) {
        viewport = viewport.child(rect_overlay(rect, w, h, false, true));
    }
    if let Some(rect) = selected_resource.and_then(|r| r.rect) {
        viewport = viewport.child(
            view()
                .absolute()
                .left(relative(rect.left as f32 / w as f32))
                .top(relative(rect.top as f32 / h as f32))
                .w(relative(rect.width() as f32 / w as f32))
                .h(relative(rect.height() as f32 / h as f32))
                .border_2()
                .border_color(crate::theme::warning)
                .pointer_events(PointerEvents::None),
        );
    }
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(
                    scope_chip(
                        tr("graphics_profiler.overlay_none"),
                        || state().with(|s| s.overlay == OverlayMode::None),
                        || state().update(|s| s.overlay = OverlayMode::None),
                    )
                    .test_id("graphics-profiler.overlay-none"),
                )
                .child(
                    scope_chip(
                        tr("graphics_profiler.overlay_bounds"),
                        || state().with(|s| s.overlay == OverlayMode::Bounds),
                        || state().update(|s| s.overlay = OverlayMode::Bounds),
                    )
                    .test_id("graphics-profiler.overlay-bounds"),
                )
                .child(
                    scope_chip(
                        tr("graphics_profiler.overlay_overdraw"),
                        || state().with(|s| s.overlay == OverlayMode::Overdraw),
                        || state().update(|s| s.overlay = OverlayMode::Overdraw),
                    )
                    .test_id("graphics-profiler.overlay-overdraw"),
                )
                .child(
                    secondary_button("−", || {
                        state().update(|s| s.zoom = s.zoom.saturating_sub(1))
                    })
                    .test_id("graphics-profiler.zoom-out")
                    .disabled(|| state().with(|s| s.zoom == 0)),
                )
                .child(
                    text(format!("{}×", 1 + zoom))
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    secondary_button("+", || state().update(|s| s.zoom = (s.zoom + 1).min(4)))
                        .test_id("graphics-profiler.zoom-in")
                        .disabled(|| state().with(|s| s.zoom == 4)),
                )
                .child(
                    secondary_button(tr("graphics_profiler.zoom_reset"), || {
                        state().update(|s| s.zoom = 0)
                    })
                    .test_id("graphics-profiler.zoom-reset"),
                ),
        )
        .child(
            scroll().horizontal().w_full().h(px(280.)).child(
                scroll().max_h(px(280.)).child(
                    view()
                        .w(px(w as f32 * scale))
                        .h(px(h as f32 * scale))
                        .items_center()
                        .justify_center()
                        .child(viewport),
                ),
            ),
        )
}

fn timeline(frame: &GraphicsFrameCapture, width: f32) -> impl IntoElement {
    let duration = frame
        .frame_time_ms
        .or_else(|| {
            frame
                .render_passes
                .iter()
                .filter_map(|p| Some(p.start_ms.unwrap_or(0.) + p.duration_ms?))
                .reduce(f64::max)
        })
        .unwrap_or(1.)
        .max(1.);
    let width = width.max(200.) * (1 << time::zoom()) as f32;
    let mut lanes = view()
        .test_id("graphics-profiler.timeline")
        .w(px(width))
        .flex_col()
        .gap_1()
        .child(time::ruler_named(
            width,
            duration,
            "graphics-profiler.ruler",
            "graphics-profiler.cursor",
        ));
    let mut cursor = 0.;
    let mut bars = view()
        .relative()
        .w(px(width))
        .h(px(48.))
        .bg(|| theme().muted)
        .overflow_hidden();
    for (index, pass) in frame.render_passes.iter().enumerate() {
        let Some(duration_ms) = pass.duration_ms else {
            continue;
        };
        let start = pass.start_ms.unwrap_or(cursor);
        cursor = cursor.max(start + duration_ms);
        let left = (start / duration).clamp(0., 1.) as f32;
        let w = (duration_ms / duration).clamp(0.002, 1.) as f32;
        let name = pass.name.clone();
        let tip = format!("{name} · {start:.2}–{:.2} ms", start + duration_ms);
        bars = bars.child(
            button()
                .test_id(&format!("graphics-profiler.pass-bar-{index}"))
                .absolute()
                .left(relative(left))
                .top(px(6. + (index % 3) as f32 * 12.))
                .w(relative(w))
                .h(px(10.))
                .bg(|| theme().ring)
                .tooltip(hint_tooltip(SharedString::from(tip.clone())))
                .on_press(move || {
                    state().update(|s| {
                        s.pass = Some(index);
                        s.draw = None;
                    });
                    message(tip.clone());
                }),
        );
    }
    if frame.render_passes.iter().all(|p| p.duration_ms.is_none()) {
        bars = bars.child(
            text(tr("graphics_profiler.no_timing"))
                .absolute()
                .left(px(6.))
                .top(px(14.))
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        );
    }
    let lanes_inner = view()
        .relative()
        .w(px(width))
        .flex_col()
        .gap_1()
        .child(bars)
        .child(time::overlay(width, duration, "graphics-profiler.hairline"));
    lanes = lanes.child(time::track_hover(lanes_inner, width, duration));
    scroll().horizontal().w_full().child(lanes)
}

fn counter_key(kind: GraphicsCounterKind) -> &'static str {
    match kind {
        GraphicsCounterKind::FrameTime => "graphics_profiler.counter_frame_time",
        GraphicsCounterKind::GpuTime => "graphics_profiler.counter_gpu_time",
        GraphicsCounterKind::GpuPower => "graphics_profiler.counter_gpu_power",
        GraphicsCounterKind::DrawCalls => "graphics_profiler.counter_draw_calls",
        GraphicsCounterKind::Triangles => "graphics_profiler.counter_triangles",
        GraphicsCounterKind::Vertices => "graphics_profiler.counter_vertices",
        GraphicsCounterKind::TextureMemory => "graphics_profiler.counter_texture_memory",
        GraphicsCounterKind::FramebufferMemory => "graphics_profiler.counter_framebuffer_memory",
    }
}

fn format_bytes(bytes: f64) -> String {
    if bytes >= 1048576. {
        format!("{:.2} MiB", bytes / 1048576.)
    } else if bytes >= 1024. {
        format!("{:.1} KiB", bytes / 1024.)
    } else {
        format!("{bytes:.0} B")
    }
}

fn format_counter(value: f64, unit: &str) -> String {
    match unit {
        "B" => format_bytes(value),
        "ms" => format!("{value:.2} ms"),
        "mW" => format!("{value:.1} mW"),
        "count" => format!("{value:.0}"),
        "%" => format!("{value:.1} %"),
        _ => format!("{value:.2} {unit}"),
    }
}

fn counters(frame: &GraphicsFrameCapture) -> impl IntoElement {
    let mut list = view()
        .test_id("graphics-profiler.counters")
        .w_full()
        .flex_col()
        .gap_1()
        .child(
            text(tr("graphics_profiler.gpu_counters"))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        );
    if frame.counters.is_empty() {
        return list.child(
            text(tr("graphics_profiler.no_counters"))
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        );
    }
    for (index, counter) in frame.counters.iter().enumerate() {
        let Some(kind) = counter.kind else {
            continue;
        };
        let label = tr(counter_key(kind))();
        let value = counter
            .value
            .map(|v| format_counter(v, &counter.unit))
            .unwrap_or_else(|| "—".into());
        let over_budget = counter
            .value
            .zip(counter.budget)
            .is_some_and(|(value, budget)| value > budget);
        let unavailable = counter.value.is_none();
        let mut row = view()
            .test_id(&format!("graphics-profiler.counter-{index}"))
            .w_full()
            .flex_col()
            .gap_0p5()
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        text(label)
                            .text_size(px(11.))
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        text(if unavailable {
                            format!("{} · {}", value, tr("graphics_profiler.unavailable")())
                        } else {
                            value
                        })
                        .text_size(px(11.))
                        .text_color(move || {
                            if unavailable {
                                theme().muted_foreground
                            } else if over_budget {
                                theme().destructive
                            } else {
                                theme().foreground
                            }
                        }),
                    ),
            );
        if let Some(budget) = counter.budget {
            let ratio = counter
                .value
                .map(|v| (v / (budget * 2.)).clamp(0., 1.) as f32)
                .unwrap_or(0.);
            row = row.child(
                view()
                    .relative()
                    .w_full()
                    .h(px(5.))
                    .rounded_full()
                    .bg(|| theme().muted)
                    .child(
                        view()
                            .absolute()
                            .inset_0()
                            .w(relative(ratio))
                            .rounded_full()
                            .bg(move || {
                                if unavailable {
                                    theme().muted_foreground.opacity(0.25)
                                } else if over_budget {
                                    theme().destructive
                                } else {
                                    crate::theme::success()
                                }
                            }),
                    ),
            );
        }
        list = list.child(row);
    }
    list
}

fn passes(frame: &GraphicsFrameCapture) -> impl IntoElement {
    let mut list = view()
        .test_id("graphics-profiler.passes")
        .w_full()
        .flex_col()
        .gap_1()
        .child(
            text(tr("graphics_profiler.render_passes"))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        );
    if frame.render_passes.is_empty() {
        return list.child(
            text(tr("graphics_profiler.no_passes"))
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        );
    }
    let selected_pass = state().with(|s| s.pass);
    let selected_draw = state().with(|s| s.draw);
    let collapsed = state().with(|s| s.collapsed.clone());
    for (p, pass) in frame.render_passes.iter().enumerate() {
        let active = selected_pass == Some(p) && selected_draw.is_none();
        let closed = collapsed.contains(&p);
        let duration = pass
            .duration_ms
            .map(|ms| format!("{ms:.2} ms"))
            .unwrap_or_else(|| "—".into());
        list = list.child(
            view()
                .test_id(&format!("graphics-profiler.pass-{p}"))
                .w_full()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    button()
                        .w(px(18.))
                        .h(px(22.))
                        .items_center()
                        .justify_center()
                        .accessibility_label(crate::controls::disclosure_label(pass.name.clone()))
                        .expanded(Some(!closed))
                        .on_press(move || {
                            state().update(|s| {
                                if !s.collapsed.remove(&p) {
                                    s.collapsed.insert(p);
                                }
                            })
                        })
                        .child(lucide_icon(
                            if closed {
                                Lucide::ChevronRight
                            } else {
                                Lucide::ChevronDown
                            },
                            13.,
                            || color(theme().muted_foreground),
                        )),
                )
                .child(
                    button()
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(22.))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .px_1()
                        .rounded(px(3.))
                        .bg(move || if active { theme().accent } else { theme().card })
                        .hover(|s| s.bg(|| theme().accent))
                        .on_press(move || {
                            state().update(|s| {
                                s.pass = Some(p);
                                s.draw = None;
                            })
                        })
                        .child(
                            text(pass.name.clone())
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(|| theme().foreground),
                        )
                        .child(
                            text(format!("{} · {duration}", pass.draw_calls.len()))
                                .text_size(px(10.5))
                                .text_color(|| theme().muted_foreground),
                        ),
                ),
        );
        if closed {
            continue;
        }
        if pass.draw_calls.is_empty() {
            list = list.child(
                text(tr("graphics_profiler.no_draw_calls"))
                    .pl(px(12.))
                    .text_size(px(10.5))
                    .text_color(|| theme().muted_foreground),
            );
        }
        for (d, call) in pass.draw_calls.iter().enumerate() {
            let active = selected_draw == Some((p, d));
            let tip = format!(
                "{} · {}{}",
                call.name,
                call.duration_ms
                    .map(|ms| format!("{ms:.2} ms"))
                    .unwrap_or_else(|| "—".into()),
                call.rect
                    .map(|r| format!(" · {}×{}", r.width(), r.height()))
                    .unwrap_or_default()
            );
            list = list.child(
                button()
                    .test_id(&format!("graphics-profiler.draw-{p}-{d}"))
                    .w_full()
                    .min_w(px(0.))
                    .h(px(21.))
                    .pl(px(16. + call.depth.min(8) as f32 * 8.))
                    .pr_1()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .rounded(px(3.))
                    .bg(move || if active { theme().accent } else { theme().card })
                    .hover(|s| s.bg(|| theme().accent))
                    .accessibility_label(SharedString::from(tip.clone()))
                    .tooltip(hint_tooltip(SharedString::from(tip.clone())))
                    .on_press(move || {
                        state().update(|s| {
                            s.pass = Some(p);
                            s.draw = Some((p, d));
                        });
                        message(tip.clone());
                    })
                    .child(
                        text(call.name.clone())
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(11.))
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        text(
                            call.duration_ms
                                .map(|ms| format!("{ms:.2} ms"))
                                .or_else(|| call.texture_bytes.map(|b| format_bytes(b as f64)))
                                .unwrap_or_else(|| "—".into()),
                        )
                        .text_size(px(10.5))
                        .text_color(|| theme().muted_foreground),
                    ),
            );
        }
    }
    list
}

fn resource_tab(
    kind: GraphicsResourceKind,
    key: &'static str,
    test_id: &'static str,
) -> AnyElement {
    scope_chip(
        tr(key),
        move || {
            state().with(|s| {
                s.resource_kind
                    .map_or(kind == GraphicsResourceKind::Texture, |k| k == kind)
            })
        },
        move || {
            state().update(|s| {
                s.resource_kind = Some(kind);
                s.resource = None;
            })
        },
    )
    .test_id(test_id)
    .into_element()
}

fn resources(frame: &GraphicsFrameCapture) -> impl IntoElement {
    let kind = state().with(|s| s.resource_kind.unwrap_or(GraphicsResourceKind::Texture));
    let selected = state().with(|s| s.resource);
    let mut view_ = view()
        .test_id("graphics-profiler.resources")
        .w_full()
        .flex_col()
        .gap_1()
        .child(
            text(tr("graphics_profiler.resources"))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .gap_1()
                .child(resource_tab(
                    GraphicsResourceKind::Texture,
                    "graphics_profiler.texture",
                    "graphics-profiler.resource-texture",
                ))
                .child(resource_tab(
                    GraphicsResourceKind::Shader,
                    "graphics_profiler.shader",
                    "graphics-profiler.resource-shader",
                ))
                .child(resource_tab(
                    GraphicsResourceKind::Framebuffer,
                    "graphics_profiler.framebuffer",
                    "graphics-profiler.resource-framebuffer",
                )),
        );
    let items: Vec<(usize, &open_deveco_core::GraphicsResource)> = frame
        .resources
        .iter()
        .enumerate()
        .filter(|(_, resource)| resource.kind == Some(kind))
        .collect();
    if items.is_empty() {
        let key = match kind {
            GraphicsResourceKind::Texture => "graphics_profiler.no_textures",
            GraphicsResourceKind::Shader => "graphics_profiler.no_shaders",
            GraphicsResourceKind::Framebuffer => "graphics_profiler.no_framebuffers",
        };
        return view_.child(
            text(tr(key))
                .test_id("graphics-profiler.no-resources")
                .whitespace_normal()
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        );
    }
    for (index, resource) in items {
        let active = selected == Some(index);
        let meta = {
            let mut facts = Vec::new();
            if let (Some(w), Some(h)) = (resource.width, resource.height) {
                facts.push(format!("{w}×{h}"));
            }
            if let Some(format) = &resource.format {
                facts.push(format.clone());
            }
            if let Some(bytes) = resource.bytes {
                facts.push(format_bytes(bytes as f64));
            }
            facts.join(" · ")
        };
        view_ = view_.child(
            button()
                .test_id(&format!("graphics-profiler.resource-{index}"))
                .w_full()
                .min_w(px(0.))
                .h(px(23.))
                .px_1p5()
                .flex_row()
                .items_center()
                .gap_2()
                .rounded(px(3.))
                .bg(move || if active { theme().accent } else { theme().card })
                .hover(|s| s.bg(|| theme().accent))
                .on_press(move || state().update(|s| s.resource = Some(index)))
                .child(
                    text(resource.name.clone())
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(11.))
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(meta)
                        .text_size(px(10.5))
                        .text_color(|| theme().muted_foreground),
                ),
        );
    }
    let selected_resource = selected
        .and_then(|i| frame.resources.get(i))
        .filter(|r| r.kind == Some(kind));
    let preview = match selected_resource {
        None => view()
            .w_full()
            .p_2()
            .rounded(px(4.))
            .bg(|| theme().card)
            .child(
                text(tr("graphics_profiler.choose_resource"))
                    .text_size(px(11.))
                    .text_color(|| theme().muted_foreground),
            )
            .into_element(),
        Some(resource) => {
            let mut preview = view()
                .test_id("graphics-profiler.preview")
                .w_full()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded(px(4.))
                .border_1()
                .border_color(|| theme().border)
                .bg(|| theme().card)
                .child(
                    text(resource.name.clone())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(11.5))
                        .text_color(|| theme().foreground),
                );
            match kind {
                GraphicsResourceKind::Texture => {
                    let visual = view()
                        .w_full()
                        .h(px(84.))
                        .rounded(px(3.))
                        .border_1()
                        .border_color(|| theme().border)
                        .bg(|| theme().muted)
                        .items_center()
                        .justify_center()
                        .child(
                            text(match (resource.width, resource.height) {
                                (Some(w), Some(h)) => format!("{w}×{h}"),
                                _ => tr("graphics_profiler.no_dimensions")().to_string(),
                            })
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground),
                        );
                    preview = preview.child(visual);
                }
                GraphicsResourceKind::Framebuffer => {
                    if let Some(png) = frame.snapshot.screenshot_png.as_deref() {
                        let uri =
                            SharedString::from(crate::panels::inspector::screenshot_data_uri(png));
                        preview = preview.child(
                            view()
                                .w_full()
                                .h(px(84.))
                                .rounded(px(3.))
                                .overflow_hidden()
                                .bg(|| theme().background)
                                .child(
                                    image(ImageSrc::from(uri))
                                        .w_full()
                                        .h_full()
                                        .object_fit(ResizeMode::Contain),
                                ),
                        );
                    } else {
                        preview = preview.child(
                            text(tr("graphics_profiler.no_image"))
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                        );
                    }
                }
                GraphicsResourceKind::Shader => {
                    let has_detail = resource.detail.is_some();
                    preview = preview.child(
                        text(resource.detail.clone().unwrap_or_else(|| {
                            tr("graphics_profiler.no_shader_details")().to_string()
                        }))
                        .whitespace_normal()
                        .text_size(px(11.))
                        .text_color(move || {
                            if has_detail {
                                theme().foreground
                            } else {
                                theme().muted_foreground
                            }
                        }),
                    );
                }
            }
            let mut facts = Vec::new();
            if let (Some(w), Some(h)) = (resource.width, resource.height) {
                facts.push(format!("{}: {w}×{h}", tr("graphics_profiler.dimensions")()));
            }
            if let Some(format) = &resource.format {
                facts.push(format!("{}: {format}", tr("graphics_profiler.format")()));
            }
            if let Some(bytes) = resource.bytes {
                facts.push(format!(
                    "{}: {}",
                    tr("graphics_profiler.bytes")(),
                    format_bytes(bytes as f64)
                ));
            }
            if let Some(detail) = &resource.detail
                && kind != GraphicsResourceKind::Shader
            {
                facts.push(format!("{}: {detail}", tr("graphics_profiler.source")()));
            }
            if resource.rect.is_some() {
                facts.push(tr("graphics_profiler.on_canvas")().to_string());
            }
            if !facts.is_empty() {
                preview = preview.child(
                    text(facts.join(" · "))
                        .whitespace_normal()
                        .text_size(px(10.5))
                        .text_color(|| theme().muted_foreground),
                );
            }
            preview.into_element()
        }
    };
    view_.child(preview)
}

fn frame_body(frame: Arc<GraphicsFrameCapture>, width: f32) -> impl IntoElement {
    let mut body = view()
        .test_id("graphics-profiler.frame")
        .w_full()
        .flex_col()
        .gap_2()
        .child(canvas(&frame, width))
        .child(timeline(&frame, width))
        .child(time::flags_bar_named("graphics-profiler"));
    if frame.layout_only {
        body = body.child(
            text(tr("graphics_profiler.layout_only"))
                .test_id("graphics-profiler.layout-only")
                .w_full()
                .whitespace_normal()
                .p_2()
                .rounded(px(4.))
                .bg(|| crate::theme::warning().opacity(0.12))
                .border_1()
                .border_color(crate::theme::warning)
                .text_size(px(11.))
                .text_color(|| theme().foreground),
        );
    }
    if frame.buffer_access_ok == Some(false) {
        body = body.child(
            text(tr("graphics_profiler.buffer_access_failed"))
                .test_id("graphics-profiler.buffer-access-failed")
                .w_full()
                .text_size(px(11.))
                .text_color(|| theme().destructive),
        );
    } else if frame.buffer_access_ok == Some(true) {
        body = body.child(
            text(tr("graphics_profiler.buffer_access_ok"))
                .test_id("graphics-profiler.buffer-access-ok")
                .w_full()
                .text_size(px(11.))
                .text_color(crate::theme::success),
        );
    }
    body.child(counters(&frame))
        .child(passes(&frame))
        .child(resources(&frame))
}

pub(crate) fn panel() -> impl IntoElement {
    let width = signal(360_f32);
    view()
        .test_id("graphics-profiler.panel")
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().card)
        .on_layout(move |bounds: &Bounds<Points>| {
            width.set((bounds.size.width.0 - 16.).max(200.));
        })
        .child(header())
        .child(
            scroll().flex_1().min_h(px(0.)).w_full().child(
                view()
                    .test_id("graphics-profiler")
                    .w_full()
                    .min_w(px(0.))
                    .p_3()
                    .flex_col()
                    .gap_2()
                    .child(toolbar())
                    .child(when(
                        || state().with(|s| s.error.is_some()),
                        || {
                            crate::panels::error_banner(|| {
                                state().with(|s| s.error.clone().unwrap_or_default())
                            })
                        },
                    ))
                    .child(when(
                        || state().with(|s| s.status.is_some()),
                        || {
                            text(|| state().with(|s| s.status.clone().unwrap_or_default()))
                                .test_id("graphics-profiler.status")
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground)
                        },
                    ))
                    .child(frames_strip())
                    .child(dynamic(move || {
                        let state_now = state().get();
                        let Some(frame) = state_now.frames.get(state_now.selected).cloned() else {
                            return view()
                                .test_id("graphics-profiler.empty")
                                .w_full()
                                .min_h(px(160.))
                                .items_center()
                                .justify_center()
                                .flex_col()
                                .gap_2()
                                .child(
                                    text(tr("graphics_profiler.empty_title"))
                                        .text_size(px(13.))
                                        .text_color(|| theme().foreground),
                                )
                                .child(
                                    text(tr("graphics_profiler.empty_hint"))
                                        .whitespace_normal()
                                        .text_size(px(11.5))
                                        .text_color(|| theme().muted_foreground),
                                )
                                .into_element();
                        };
                        frame_body(frame, width.get()).into_element()
                    })),
            ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{app_services, set_app_services};
    use nsh_engine::{EngineConfig, Points, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreResult, DeviceInfo, DeviceService, DeviceState, GraphicsCounter,
        GraphicsCounterKind, GraphicsDrawCall, GraphicsPassKind, GraphicsRenderPass,
        GraphicsResource, GraphicsStep, ProfileSampleKind, UiInspectorSnapshot,
    };
    use std::time::Duration;

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    struct TestDevice(Vec<DeviceInfo>);
    impl DeviceService for TestDevice {
        fn name(&self) -> &'static str {
            "graphics-ui-device"
        }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            Ok(self.0.clone())
        }
        fn install_package(&self, _: &str, _: &std::path::Path) -> CoreResult<()> {
            unreachable!()
        }
    }

    struct TestProfiler {
        frame: GraphicsFrameCapture,
    }
    impl open_deveco_core::ProfilerService for TestProfiler {
        fn name(&self) -> &'static str {
            "graphics-ui-profiler"
        }
        fn start_capture(&self, _: &str, _: ProfileSampleKind) -> CoreResult<()> {
            Ok(())
        }
        fn stop_capture(&self, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn capture_graphics_profiler(
            &self,
            _: &str,
            _: &str,
            _: &open_deveco_core::GraphicsProfilerPreferences,
            _: &AtomicBool,
        ) -> CoreResult<Vec<GraphicsFrameCapture>> {
            Ok(vec![self.frame.clone()])
        }
    }

    fn sample_frame() -> GraphicsFrameCapture {
        let rect = UiRect {
            left: 0,
            top: 0,
            right: 720,
            bottom: 1280,
        };
        let draw = GraphicsDrawCall {
            name: "CanvasNode".into(),
            rect: Some(rect),
            duration_ms: Some(2.),
            texture_bytes: Some(4096),
            shader: Some("ui.vs".into()),
            ..Default::default()
        };
        GraphicsFrameCapture {
            snapshot: UiInspectorSnapshot {
                screen_width: 720,
                screen_height: 1280,
                ..Default::default()
            },
            layout_only: false,
            steps: vec![GraphicsStep {
                name: "CanvasNode".into(),
                rect,
                duration_ms: Some(2.),
                ..Default::default()
            }],
            frame_time_ms: Some(12.5),
            gpu_time_ms: Some(4.2),
            gpu_power_mw: Some(55.),
            buffer_access_ok: Some(true),
            render_passes: vec![GraphicsRenderPass {
                name: "Main pass".into(),
                kind: Some(GraphicsPassKind::Render),
                rect: Some(rect),
                start_ms: Some(0.),
                duration_ms: Some(5.),
                draw_calls: vec![draw.clone()],
            }],
            draw_calls: vec![draw],
            resources: vec![
                GraphicsResource {
                    kind: Some(GraphicsResourceKind::Texture),
                    name: "CanvasNode texture".into(),
                    width: Some(256),
                    height: Some(256),
                    format: Some("RGBA8888".into()),
                    bytes: Some(4096),
                    rect: Some(rect),
                    detail: Some("CanvasNode".into()),
                },
                GraphicsResource {
                    kind: Some(GraphicsResourceKind::Shader),
                    name: "ui.vs".into(),
                    detail: Some("ui.pipe".into()),
                    ..Default::default()
                },
                GraphicsResource {
                    kind: Some(GraphicsResourceKind::Framebuffer),
                    name: "Main framebuffer".into(),
                    width: Some(720),
                    height: Some(1280),
                    bytes: Some(8192),
                    rect: Some(rect),
                    ..Default::default()
                },
            ],
            counters: vec![
                GraphicsCounter {
                    kind: Some(GraphicsCounterKind::FrameTime),
                    unit: "ms".into(),
                    value: Some(12.5),
                    budget: Some(16.6),
                },
                GraphicsCounter {
                    kind: Some(GraphicsCounterKind::GpuTime),
                    unit: "ms".into(),
                    value: Some(4.2),
                    budget: Some(16.6),
                },
                GraphicsCounter {
                    kind: Some(GraphicsCounterKind::GpuPower),
                    unit: "mW".into(),
                    value: Some(55.),
                    budget: None,
                },
                GraphicsCounter {
                    kind: Some(GraphicsCounterKind::Triangles),
                    unit: "count".into(),
                    value: None,
                    budget: None,
                },
            ],
            ..Default::default()
        }
    }

    #[component]
    fn GalleryHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::ZhCn);
        view().size_full().flex_col().child(
            scroll()
                .w_full()
                .child(super::super::analysis::gallery_test_panel()),
        )
    }

    #[component]
    fn GraphicsHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let device: Arc<dyn DeviceService> = Arc::new(TestDevice(vec![DeviceInfo {
            id: "dev-1".into(),
            name: "Test".into(),
            is_emulator: false,
            state: DeviceState::Online,
        }]));
        store::discover_devices(device, false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!("selected={:?}", store::selected_online_device())
            }))
            .child(view().flex_1().min_h(px(0.)).child(panel()))
    }

    #[test]
    fn graphics_profiler_captures_browses_resources_and_shares_time_ruler() -> Result<(), String> {
        let old = app_services();
        let _restore = Restore(old.clone());
        set_app_services(AppServices {
            device: Arc::new(TestDevice(vec![DeviceInfo {
                id: "dev-1".into(),
                name: "Test".into(),
                is_emulator: false,
                state: DeviceState::Online,
            }])),
            profiler: Arc::new(TestProfiler {
                frame: sample_frame(),
            }),
            ..old
        });
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<GraphicsHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(Points(900.), Points(820.));
        let mut app = Headless::start(config).expect("graphics harness");
        app.wait_for("id:graphics-profiler.panel")?;
        app.wait_for("selected=Some(\"dev-1\")")?;
        app.wait_for("id:graphics-profiler.empty")?;
        app.clear("id:graphics-profiler.bundle")?;
        app.type_text("id:graphics-profiler.bundle", "org.demo")?;
        app.press("id:graphics-profiler.capture")?;
        app.wait_for("id:graphics-profiler.frame-0")?;
        app.wait_for("id:graphics-profiler.pass-0")?;
        app.wait_for("id:graphics-profiler.draw-0-0")?;
        app.wait_for("id:graphics-profiler.counter-0")?;
        app.wait_for("id:graphics-profiler.buffer-access-ok")?;
        // GPU counter shows a reported value and an explicit unavailable row.
        app.wait_for("4.20 ms")?;
        app.wait_for("— · Unavailable")?;
        app.press("id:graphics-profiler.draw-0-0")?;
        app.press("id:graphics-profiler.overlay-bounds")?;
        app.press("id:graphics-profiler.overlay-overdraw")?;
        app.press("id:graphics-profiler.zoom-in")?;
        app.wait_for("2×")?;
        app.press("id:graphics-profiler.zoom-reset")?;
        app.wait_for("1×")?;
        // Texture, shader and framebuffer previews.
        app.wait_for("id:graphics-profiler.resource-0")?;
        app.press("id:graphics-profiler.resource-0")?;
        app.wait_for("id:graphics-profiler.preview")?;
        app.wait_for("256×256")?;
        app.press("id:graphics-profiler.resource-shader")?;
        app.wait_for("id:graphics-profiler.resource-1")?;
        app.press("id:graphics-profiler.resource-1")?;
        app.wait_for("ui.pipe")?;
        app.press("id:graphics-profiler.resource-framebuffer")?;
        app.wait_for("id:graphics-profiler.resource-2")?;
        app.press("id:graphics-profiler.resource-2")?;
        app.wait_for("text:/Bytes: 8\\.0 KiB/")?;
        // Shared ruler cursor, user flag and synchronized hairline.
        app.wait_for("id:graphics-profiler.ruler")?;
        app.hover("id:graphics-profiler.ruler")?;
        app.wait_for("id:graphics-profiler.add-flag")?;
        app.press("id:graphics-profiler.add-flag")?;
        app.wait_for("id:graphics-profiler.flag-1")?;
        app.press("id:graphics-profiler.remove-flag-1")?;
        app.wait_for_gone("id:graphics-profiler.flag-1", Duration::from_secs(1))?;
        app.press("id:graphics-profiler.clear-frames")?;
        app.wait_for("id:graphics-profiler.empty")?;
        Ok(())
    }

    #[component]
    fn UnavailableHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        view()
            .size_full()
            .flex_col()
            .child(view().flex_1().min_h(px(0.)).child(panel()))
    }

    #[test]
    fn graphics_profiler_reports_no_device_without_enabling_capture() -> Result<(), String> {
        let old = app_services();
        let _restore = Restore(old.clone());
        set_app_services(AppServices {
            device: Arc::new(TestDevice(Vec::new())),
            profiler: Arc::new(TestProfiler {
                frame: sample_frame(),
            }),
            ..old
        });
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(760.), Points(700.)),
            ..EngineConfig::new(nsh_testing::windowed_root::<UnavailableHarness>())
        })
        .expect("graphics unavailable harness");
        app.wait_for("id:graphics-profiler.no-device")?;
        app.wait_for("id:graphics-profiler.empty")?;
        let capture = app
            .screen()
            .accessibility(Some("id:graphics-profiler.capture"))?
            .ok_or("capture button missing")?;
        assert!(capture.disabled);
        let launch = app
            .screen()
            .accessibility(Some("id:graphics-profiler.launch"))?
            .ok_or("launch button missing")?;
        assert!(launch.disabled);
        Ok(())
    }

    #[test]
    fn scenario_gallery_shows_templates_lanes_and_parameters() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<GalleryHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(Points(980.), Points(760.));
        let mut app = Headless::start(config).expect("gallery harness");
        app.wait_for("id:profiler.gallery")?;
        app.wait_for("场景模板库")?;
        app.wait_for("id:panels.profiler_frame")?;
        app.wait_for("id:profile_view.allocation")?;
        app.wait_for("进程: pid")?;
        app.wait_for("帧预算: 60 / 120 Hz")?;
        app.press("id:panels.profiler_memory")?;
        app.wait_for("selected=Memory")?;
        Ok(())
    }
}
