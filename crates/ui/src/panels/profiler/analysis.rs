//! Recording controls and asynchronous report delivery for the Profiler tool window.
mod charts;
mod requests;
mod snapshots;

use super::error_banner;
use crate::{
    controls::{
        button, config_menu, icon_button, lucide_icon, menu_action, primary_icon_button,
        scope_chip, secondary_icon_button, text_field, version_badge,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store,
};
use nsh_base::{resizable_panel, resizable_panel_group, theme};
use nsh_core::{
    file_dialog::{FileFilter, OpenDialog},
    geometry::Axis,
    prelude::*,
};
use open_deveco_core::{
    CoreResult, DeviceProcessInfo, ProfileReport, ProfileSampleKind as Kind, ProfileTarget,
    ProfilerService,
};
use std::{path::PathBuf, sync::Arc, time::Duration};

#[derive(Clone, Default)]
struct State {
    kind: Option<Kind>,
    target: Option<ProfileTarget>,
    bundle: String,
    processes: Option<(String, Arc<[DeviceProcessInfo]>)>,
    selected: Option<(String, DeviceProcessInfo)>,
    busy: bool,
    report: Option<Arc<ProfileReport>>,
    history: snapshots::History,
    download: Option<Arc<std::sync::atomic::AtomicBool>>,
    error: Option<SharedString>,
}

fn state() -> Signal<State> {
    crate::projects::local::<State>()
}
pub(super) fn profiler_kind() -> Kind {
    state().with(|s| s.kind.unwrap_or(Kind::Frame))
}
fn locked() -> bool {
    state().with(|s| s.busy || s.target.is_some()) || requests::recording()
}
fn busy() -> bool {
    state().with(|s| s.busy)
}
fn needs_process(kind: Kind) -> bool {
    !matches!(kind, Kind::Launch | Kind::Trace | Kind::Network)
}
fn error(message: impl Into<SharedString>) {
    state().update(|s| s.error = Some(message.into()))
}
fn device() -> Option<String> {
    store::selected_online_device()
}
fn bundle() -> String {
    let name = state().with(|s| s.bundle.trim().to_owned());
    if name.is_empty() {
        store::attach_defaults().0.trim().to_owned()
    } else {
        name
    }
}
fn device_changed(id: Option<&str>) {
    let stale = state().with_untracked(|s| {
        s.selected
            .as_ref()
            .is_some_and(|(old, _)| Some(old.as_str()) != id)
            || s.processes
                .as_ref()
                .is_some_and(|(old, _)| Some(old.as_str()) != id)
    });
    if stale {
        state().update(|s| {
            if let Some((_, p)) = s.selected.take()
                && p.bundle_name == s.bundle
            {
                s.bundle.clear();
            }
            s.processes = None;
        });
    }
}

enum Action {
    Start(ProfileTarget),
    Stop(String),
    Import(Vec<PathBuf>),
    Pull(String, String, Arc<std::sync::atomic::AtomicBool>),
    Select(usize, bool),
    Cancel,
}
enum ResultView {
    Started(ProfileTarget),
    Report(Arc<ProfileReport>),
    Heap(snapshots::History, Arc<ProfileReport>),
    Canceled,
}

fn collect(
    profiler: &dyn ProfilerService,
    action: Action,
    device: &dyn open_deveco_core::DeviceService,
    mut history: snapshots::History,
    invalid: String,
    snapshot: String,
    no_data: String,
) -> CoreResult<ResultView> {
    let report = match action {
        Action::Import(paths) => return history.load(profiler, paths, invalid),
        Action::Select(index, compare) => {
            history.select(index, compare);
            return history.display(profiler);
        }
        Action::Pull(id, bundle, cancel) => {
            let report = snapshots::fetch(device, profiler, &id, &bundle, &cancel)?;
            history.push(format!("{bundle} · OOM"), report);
            return history.display(profiler);
        }
        Action::Cancel => {
            profiler.cancel_capture();
            return Ok(ResultView::Canceled);
        }
        request => {
            let id = match request {
                Action::Start(t) => {
                    profiler.start_target(t.clone())?;
                    if t.kind != Kind::Heap {
                        return Ok(ResultView::Started(t));
                    }
                    t.device_id
                }
                Action::Stop(id) => id,
                _ => unreachable!(),
            };
            profiler.stop_capture(&id)?;
            profiler
                .latest_report()
                .ok_or(open_deveco_core::CoreError::Internal(no_data))?
        }
    };
    if report.heap.is_some() {
        history.push(snapshot, report);
        return history.display(profiler);
    }
    Ok(ResultView::Report(Arc::new(report)))
}

fn heap_baselines() -> Vec<(usize, String)> {
    state().with(|s| s.history.choices())
}
fn heap_baseline() -> Option<usize> {
    state().with(|s| s.history.baseline)
}
fn compare_with(index: usize) {
    if !locked() {
        dispatch(Action::Select(index, true))
    }
}

fn dispatch(action: Action) {
    if busy() {
        return;
    }
    if let Action::Select(index, compare) = &action
        && !state().with_untracked(|s| {
            s.history.can_select(
                *index,
                *compare,
                s.report.as_ref().is_some_and(|r| r.heap.is_some()),
            )
        })
    {
        return;
    }
    let services = app_services();
    let tools = store::current_toolchain();
    let process = state().with_untracked(|s| s.selected.clone());
    let stale = nsh_core::t!("attach.stale");
    let changing_baseline = matches!(action, Action::Select(_, true));
    let no_data = nsh_core::t!("failures.profile");
    let history = state().with_untracked(|s| s.history.clone());
    let invalid = nsh_core::t!("profile_view.import_limit");
    let snapshot = nsh_core::t!("profile_view.snapshot");
    state().update(|s| {
        s.busy = true;
        s.error = None;
    });
    crate::plugins::background_task(
        move |_| {
            if matches!(&action, Action::Pull(..)) {
                services.device.configure_toolchain(&tools);
            }
            if let Action::Start(t) = &action {
                services.device.configure_toolchain(&tools);
                if t.pid.is_some()
                    && let Some((id, process)) = process
                    && (id != t.device_id
                        || !services
                            .device
                            .list_processes(&id)
                            .map_err(|e| e.to_string())?
                            .contains(&process))
                {
                    return Err(stale);
                }
            }
            collect(
                services.profiler.as_ref(),
                action,
                services.device.as_ref(),
                history,
                invalid,
                snapshot,
                no_data,
            )
            .map_err(|e| e.to_string())
        },
        move |outcome| {
            if !changing_baseline && outcome.is_ok() {
                charts::reset();
            }
            state().update(|s| {
                s.busy = false;
                s.download = None;
                s.target = None;
                match outcome {
                    Ok(ResultView::Started(t)) => {
                        s.target = Some(t);
                        s.report = None;
                    }
                    Ok(ResultView::Report(report)) => {
                        s.kind = report.kind;
                        s.report = Some(report);
                    }
                    Ok(ResultView::Heap(history, report)) => {
                        s.kind = Some(Kind::Heap);
                        s.history = history;
                        s.report = Some(report);
                    }
                    Ok(ResultView::Canceled) => s.report = None,
                    Err(e) => s.error = Some(e.into()),
                }
            });
        },
    )
}

fn process_list_open() -> bool {
    state().with(|s| s.processes.is_some())
}
fn toggle_process_list() {
    if process_list_open() {
        state().update(|s| s.processes = None);
        return;
    }
    let Some(id) = device() else {
        error(tr("panels.profiler_no_device")());
        return;
    };
    let service = app_services().device;
    let tools = store::current_toolchain();
    let expected = id.clone();
    state().update(|s| {
        s.busy = true;
        s.error = None;
    });
    crate::plugins::background_task(
        move |_| {
            service.configure_toolchain(&tools);
            let rows = service.list_processes(&id).map_err(|e| e.to_string())?;
            Ok((id, Arc::<[DeviceProcessInfo]>::from(rows)))
        },
        move |result| {
            state().update(|s| {
                s.busy = false;
                if device().as_ref() != Some(&expected) {
                    return;
                }
                match result {
                    Ok(list) => s.processes = Some(list),
                    Err(e) => s.error = Some(e.into()),
                }
            })
        },
    );
}
fn process_picker() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_1()
        .child(
            view()
                .w_full()
                .min_w(px(0.))
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    text_field()
                        .test_id("profiler.bundle")
                        .flex_1()
                        .min_w(px(0.))
                        .placeholder(|| {
                            if process_list_open() {
                                nsh_core::t!("attach.filter")
                            } else {
                                tr_string("panels.profiler_target")()
                            }
                        })
                        .value(|| state().with(|s| s.bundle.clone()))
                        .on_change(|v: &str| {
                            state().update(|s| {
                                s.bundle = v.to_owned();
                                s.selected = None;
                            })
                        })
                        .disabled(locked),
                )
                .child(
                    icon_button(
                        Lucide::ChevronDown,
                        tr("attach.all"),
                        process_list_open,
                        toggle_process_list,
                    )
                    .disabled(locked),
                ),
        )
        .child(when(process_list_open, || {
            dynamic(|| {
                let mut items = view().w_full().flex_col();
                let (list, q) = state().with(|s| {
                    let filter = if s.selected.is_some() {
                        String::new()
                    } else {
                        s.bundle.to_lowercase()
                    };
                    (s.processes.clone(), filter)
                });
                let mut count = 0;
                if let Some((id, processes)) = list {
                    for p in processes.iter().filter(|p| {
                        p.bundle_name.to_lowercase().contains(&q) || p.pid.to_string().contains(&q)
                    }) {
                        let label = format!("{}  ·  {}", p.pid, p.bundle_name);
                        let selected = (id.clone(), p.clone());
                        items = items.child(
                            button()
                                .w_full()
                                .min_w(px(0.))
                                .h(px(23.))
                                .px_1()
                                .hover(|s| s.bg(|| theme().accent))
                                .on_press(move || {
                                    state().update(|s| {
                                        s.bundle = selected.1.bundle_name.clone();
                                        s.selected = Some(selected.clone());
                                        s.processes = None;
                                    })
                                })
                                .child(
                                    text(label)
                                        .w_full()
                                        .truncate()
                                        .text_size(px(11.5))
                                        .text_color(|| theme().foreground),
                                ),
                        );
                        count += 1;
                    }
                }
                if count == 0 {
                    items = items.child(
                        text(tr("attach.empty"))
                            .text_size(px(11.))
                            .text_color(|| theme().muted_foreground),
                    );
                }
                scroll()
                    .w_full()
                    .h(px(count.clamp(1, 6) as f32 * 23.))
                    .child(items)
                    .into_element()
            })
        }))
}

fn record() {
    if busy() {
        return;
    }
    if crate::companion::supported() {
        error(tr("companion.desktop")());
        return;
    }
    if let Some(id) = state().with_untracked(|s| s.target.as_ref().map(|t| t.device_id.clone())) {
        dispatch(Action::Stop(id));
        return;
    }
    let kind = profiler_kind();
    if kind == Kind::Network {
        requests::toggle();
        return;
    }
    let Some(device_id) = device() else {
        error(tr("panels.profiler_no_device")());
        return;
    };
    let mut bundle_name = if needs_process(kind) {
        bundle()
    } else {
        state().with_untracked(|s| s.bundle.trim().to_owned())
    };
    if needs_process(kind) && bundle_name.is_empty() {
        error(tr("panels.profiler_target")());
        return;
    }
    let mut pid = None;
    if needs_process(kind)
        && let Some((_, p)) = state().with_untracked(|s| s.selected.clone())
    {
        pid = Some(p.pid);
        bundle_name = p
            .bundle_name
            .split(':')
            .next()
            .unwrap_or_default()
            .to_owned();
    }
    state().update(|s| s.processes = None);
    dispatch(Action::Start(ProfileTarget {
        device_id,
        bundle_name,
        kind,
        pid,
    }));
}

fn import() {
    spawn(async {
        let title = nsh_core::t!("panels.profiler_import");
        let dialog = OpenDialog::files()
            .multiple(true)
            .title(nsh_core::t!("profile_view.import"))
            .button_label(nsh_core::t!("modals.ok"))
            .filter(FileFilter::new(
                title,
                [
                    "cpuprofile",
                    "rawheap",
                    "heapsnapshot",
                    "json",
                    "ftrace",
                    "trace",
                    "txt",
                ],
            ));
        match pick_paths(dialog).await {
            Ok(Some(files)) if !locked() => {
                if !files.is_empty() {
                    dispatch(Action::Import(files))
                }
            }
            Err(e) => error(e),
            _ => {}
        }
    });
}
fn update_live() {
    let kind = profiler_kind();
    if !matches!(kind, Kind::Network | Kind::Memory | Kind::Energy)
        || !state().with_untracked(|s| s.target.is_some() && !s.busy)
    {
        return;
    }
    if kind == Kind::Energy {
        let energy = app_services().profiler.live_energy();
        if let Some(last) = energy.last() {
            let duration_ms = last.time_ms as u64;
            state().update(|s| {
                s.report = Some(Arc::new(ProfileReport {
                    kind: Some(kind),
                    duration_ms,
                    energy,
                    ..Default::default()
                }))
            });
        }
        return;
    }
    let timeline = app_services().profiler.live_timeline();
    if let Some(last) = timeline.last() {
        let duration_ms = last.time_ms as u64;
        state().update(|s| {
            s.report = Some(Arc::new(ProfileReport {
                kind: Some(kind),
                duration_ms,
                timeline,
                ..Default::default()
            }))
        })
    }
}

fn select_kind(kind: Kind) {
    if locked() {
        return;
    }
    if kind != profiler_kind() {
        charts::clear_chart();
    }
    state().update(|s| {
        s.kind = Some(kind);
        s.error = None;
        s.processes = None;
    });
}

// Keep the category order of the desktop profiler and only offer collectors
// provided by this host.
const PAGES: &[&[(Kind, &str, Lucide)]] = &[
    &[
        (Kind::Frame, "panels.profiler_frame", Lucide::LayoutGrid),
        (Kind::Launch, "panels.profiler_launch", Lucide::Rocket),
        (Kind::Heap, "profile_view.snapshot", Lucide::Camera),
        (Kind::Memory, "panels.profiler_memory", Lucide::MemoryStick),
    ],
    &[(Kind::Energy, "energy_view.title", Lucide::BatteryCharging)],
    &[
        (Kind::Network, "panels.profiler_network", Lucide::Globe),
        (Kind::Trace, "panels.profiler_trace", Lucide::Clock),
    ],
    &[
        (Kind::Cpu, "panels.profiler_cpu", Lucide::Cpu),
        (
            Kind::NativeCpu,
            "panels.profiler_native",
            Lucide::SquareCode,
        ),
    ],
];

fn page_index() -> usize {
    let kind = profiler_kind();
    PAGES
        .iter()
        .position(|p| p.iter().any(|e| e.0 == kind))
        .unwrap_or_default()
}

fn scenes() -> impl IntoElement {
    let page = computed(page_index);
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .gap(px(2.))
                .justify_center()
                .items_center()
                .child(dynamic(move || {
                    PAGES[page.get()]
                        .iter()
                        .map(|&(kind, key, icon)| {
                            let selected = move || profiler_kind() == kind;
                            let accent = move || match kind {
                                Kind::Heap => crate::icons::Tone::Error.color(),
                                Kind::Energy => crate::icons::Tone::Success.color(),
                                Kind::Network => crate::icons::Tone::Data.color(),
                                _ => theme().primary,
                            };
                            button()
                                .test_id(key)
                                .w(px(70.))
                                .flex_shrink_0()
                                .flex_col()
                                .items_center()
                                .gap_1()
                                .accessibility_label(tr(key))
                                .tooltip(crate::controls::hint_tooltip(tr(key)))
                                .selected(selected)
                                .disabled(locked)
                                .on_press(move || select_kind(kind))
                                .child(
                                    view()
                                        .size(px(48.))
                                        .rounded_full()
                                        .items_center()
                                        .justify_center()
                                        .border_1()
                                        .border_color(|| theme().border)
                                        .bg(move || {
                                            if selected() {
                                                accent()
                                            } else {
                                                theme().background
                                            }
                                        })
                                        .child(lucide_icon(icon, 23., move || {
                                            color(if selected() {
                                                theme().primary_foreground
                                            } else {
                                                theme().muted_foreground
                                            })
                                        })),
                                )
                                .child(
                                    text(tr(key))
                                        .max_w(px(68.))
                                        .text_size(px(12.))
                                        .truncate()
                                        .text_color(|| theme().foreground),
                                )
                                .into_element()
                        })
                        .collect::<Vec<_>>()
                })),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .justify_center()
                .child(
                    icon_button(
                        Lucide::ChevronLeft,
                        tr("profile_view.previous_page"),
                        || false,
                        move || {
                            select_kind(PAGES[(page.get() + PAGES.len() - 1) % PAGES.len()][0].0)
                        },
                    )
                    .test_id("profiler.previous")
                    .disabled(locked),
                )
                .children(PAGES.iter().enumerate().map(move |(n, items)| {
                    button()
                        .test_id(&format!("profiler.page.{n}"))
                        .accessibility_label(tr(items[0].1))
                        .selected(move || page.get() == n)
                        .w(px(22.))
                        .h(px(18.))
                        .items_center()
                        .justify_center()
                        .disabled(locked)
                        .on_press(move || select_kind(items[0].0))
                        .child(view().size(px(7.)).rounded_full().bg(move || {
                            if page.get() == n {
                                theme().primary
                            } else {
                                theme().border
                            }
                        }))
                        .into_element()
                }))
                .child(
                    icon_button(
                        Lucide::ChevronRight,
                        tr("profile_view.next_page"),
                        || false,
                        move || select_kind(PAGES[(page.get() + 1) % PAGES.len()][0].0),
                    )
                    .test_id("profiler.next")
                    .disabled(locked),
                ),
        )
        .child(
            text(|| {
                tr(match profiler_kind() {
                    Kind::Heap => "panels.profiler_heap_help",
                    Kind::Network => "profile_view.network_help",
                    Kind::Energy => "energy_view.help",
                    Kind::Launch => "panels.profiler_launch_help",
                    _ => "panels.profiler_no_report",
                })()
            })
            .w_full()
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground),
        )
}

fn primary_label() -> SharedString {
    tr(if busy() {
        "panels.profiler_busy"
    } else if locked() {
        "panels.profiler_stop"
    } else {
        "profile_view.create"
    })()
}

fn session() -> impl IntoElement {
    let menu_width = signal(px(288.));
    view()
        .w_full()
        .min_w(px(0.))
        .on_layout(move |bounds: &Bounds<Points>| {
            menu_width.set(px((bounds.size.width.0 - 2.).clamp(80., 288.)));
        })
        .flex_col()
        .gap_3()
        .child(
            view()
                .w_full()
                .border_1()
                .border_color(|| theme().input)
                .rounded(px(4.))
                .child(crate::workspace::device_menu(move || menu_width.get())),
        )
        .child(when(
            || needs_process(profiler_kind()) || profiler_kind() == Kind::Network,
            process_picker,
        ))
        .child(config_menu(
            Lucide::Activity,
            tr("panels.profiler_realtime"),
            move || menu_width.get(),
            [
                (Kind::Memory, "panels.profiler_memory"),
                (Kind::Network, "panels.profiler_network"),
                (Kind::Energy, "energy_view.title"),
            ]
            .into_iter()
            .map(|(kind, key)| {
                menu_action(tr(key), move || {
                    select_kind(kind);
                    record();
                })
                .disabled(locked)
                .into_element()
            })
            .collect(),
        ))
        .child(scenes())
        .child(when(
            || profiler_kind() == Kind::Heap,
            || {
                secondary_icon_button(
                    Lucide::ArrowDownToLine,
                    tr("profile_view.pull"),
                    snapshots::pull,
                )
                .test_id("profiler.pull")
                .disabled(locked)
            },
        ))
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .justify_end()
                .child(when(
                    || state().with(|s| s.download.is_some()),
                    || {
                        secondary_icon_button(Lucide::X, tr("modals.cancel"), || {
                            state().with_untracked(|s| {
                                if let Some(token) = &s.download {
                                    token.store(true, std::sync::atomic::Ordering::Release)
                                }
                            });
                        })
                    },
                ))
                .child(
                    when(
                        || state().with(|s| s.target.is_some()),
                        || {
                            secondary_icon_button(Lucide::X, tr("panels.profiler_discard"), || {
                                dispatch(Action::Cancel)
                            })
                            .disabled(busy)
                        },
                    )
                    .otherwise(|| {
                        secondary_icon_button(Lucide::Upload, tr("profile_view.open"), import)
                            .disabled(locked)
                    }),
                )
                .child(
                    primary_icon_button(
                        || {
                            if busy() {
                                Lucide::LoaderCircle
                            } else if locked() {
                                Lucide::Square
                            } else {
                                Lucide::Activity
                            }
                        },
                        primary_label,
                        record,
                    )
                    .test_id("profiler.create")
                    .disabled(|| {
                        busy()
                            || (profiler_kind() == Kind::Network
                                && !state().with(|s| s.target.is_some())
                                && !requests::can_toggle())
                    }),
                ),
        )
}

fn assistant() -> impl IntoElement {
    let mut guide = view().w_full().flex_col().gap_2();
    for key in [
        "panels.profiler_no_report",
        "panels.profiler_heap_help",
        "panels.profiler_network_help",
        "panels.profiler_launch_help",
    ] {
        guide = guide.child(
            text(tr(key))
                .w_full()
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        );
    }
    guide
}

fn sidebar(help: Signal<bool>) -> impl IntoElement {
    view()
        .test_id("profiler-session")
        .w_full()
        .min_w(px(0.))
        .p_4()
        .flex_col()
        .gap_2()
        .child(when(
            || state().with(|s| s.target.is_some()),
            || version_badge(tr("panels.profiler_recording")),
        ))
        .child(when(move || help.get(), assistant).otherwise(session))
        .child(crate::panels::quality::graphics_button())
}

// The left-hand scene chooses the next collector. Keep displaying the
// current session until a different capture or import supersedes it.
fn displayed_kind() -> Kind {
    let scene = profiler_kind();
    if scene == Kind::Network && requests::has_results() {
        return scene;
    }
    state().with(|s| s.report.as_ref().and_then(|r| r.kind).unwrap_or(scene))
}

fn results(heap: bool) -> impl IntoElement {
    view()
        .test_id("profiler-report")
        .w_full()
        .min_w(px(0.))
        .when(heap, |v| v.h_full().min_h(px(0.)))
        .flex_col()
        .p_2()
        .gap_2()
        .child(when(
            || profiler_kind() == Kind::Heap || displayed_kind() == Kind::Heap,
            snapshots::markers,
        ))
        .child(when(
            || state().with(|s| s.error.is_some()),
            || error_banner(|| state().with(|s| s.error.clone().unwrap_or_default())),
        ))
        .child(when(|| profiler_kind() == Kind::Network, requests::body))
        .child(when(
            || {
                displayed_kind() != Kind::Network
                    || state().with(|s| {
                        s.report
                            .as_ref()
                            .is_some_and(|r| r.kind == Some(Kind::Network))
                    })
            },
            report,
        ))
}

pub(super) fn body(help: Signal<bool>) -> impl IntoElement {
    let online = computed(device);
    effect(move || device_changed(online.get().as_deref()));
    requests::observe_target();
    let _timer = set_interval(Duration::from_secs(1), update_live);
    // A tall side dock has room to stack the session above the report.
    let stacked = signal(false);
    view()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .on_layout(move |frame: &Bounds<Points>| {
            stacked.set(frame.size.width < px(460.) && frame.size.height >= px(360.));
        })
        .child(
            resizable_panel_group()
                .axis(move || {
                    if stacked.get() {
                        Axis::Vertical
                    } else {
                        Axis::Horizontal
                    }
                })
                .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                .child(
                    resizable_panel()
                        .size(move || Some(if stacked.get() { px(205.) } else { px(320.) }))
                        .min_size(move || if stacked.get() { px(108.) } else { px(186.) })
                        .child(scroll().size_full().child(sidebar(help))),
                )
                .child(
                    resizable_panel()
                        .min_size(move || if stacked.get() { px(124.) } else { px(216.) })
                        .child(
                            when(
                                || {
                                    displayed_kind() == Kind::Heap
                                        && state().with(|s| {
                                            s.report.as_ref().is_some_and(|r| r.heap.is_some())
                                        })
                                },
                                || results(true),
                            )
                            .otherwise(|| scroll().size_full().child(results(false))),
                        ),
                ),
        )
}

fn report() -> impl IntoElement {
    // Scene and process editing share State with the report. Keep the
    // rendered inspector mounted, without a deep comparison of heap data.
    #[derive(Clone)]
    struct Report(Arc<ProfileReport>);
    impl PartialEq for Report {
        fn eq(&self, other: &Self) -> bool {
            Arc::ptr_eq(&self.0, &other.0)
        }
    }
    let display = computed(|| {
        let kind = displayed_kind();
        state().with(|s| (kind, s.target.clone(), s.report.clone().map(Report)))
    });
    dynamic(move || {
        let (kind, target, report) = display.get();
        let mut content = view().w_full().min_w(px(0.)).flex_col().gap_1p5();
        if let Some(t) = &target {
            content = content.child(
                text(format!("{}  {}", t.device_id, t.bundle_name))
                    .truncate()
                    .text_size(px(11.))
                    .text_color(|| theme().destructive),
            );
        }
        if let Some(Report(r)) = report.filter(|r| r.0.kind == Some(kind)) {
            if kind == Kind::Heap && r.heap.is_some() {
                return charts::report(r, kind).into_element();
            }
            content = content.child(charts::report(r, kind));
        } else {
            let key = match kind {
                Kind::Energy => "energy_view.help",
                Kind::Launch => "panels.profiler_launch_help",
                Kind::Network => "panels.profiler_network_help",
                Kind::Heap => "panels.profiler_heap_help",
                _ if target.is_some() => "panels.profiler_recording",
                _ => "panels.profiler_no_report",
            };
            content = content.child(
                view()
                    .w_full()
                    .min_h(px(100.))
                    .gap_2()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(
                        text("P")
                            .text_size(px(52.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(|| crate::icons::Tone::Success.color()),
                    )
                    .child(
                        text(tr("profile_view.welcome"))
                            .text_center()
                            .text_size(px(14.))
                            .text_color(|| theme().foreground),
                    )
                    .child(
                        text(tr(key))
                            .w_full()
                            .text_center()
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    ),
            )
        }
        content.into_element()
    })
}
