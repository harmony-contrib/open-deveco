//! Recording controls and asynchronous report delivery for the Profiler tool window.
mod charts;
mod gallery;
mod requests;
mod sessions;
mod snapshots;

use super::error_banner;
use crate::{
    controls::{
        button, config_menu, icon_button, menu_action, primary_icon_button, scope_chip,
        secondary_icon_button, text_field, version_badge,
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
    ProfilerService, UiInspectorNode,
};
use std::{path::PathBuf, sync::Arc, time::Duration};

#[derive(Clone, Default)]
struct State {
    kind: Option<Kind>,
    target: Option<ProfileTarget>,
    monitor: Option<ProfileTarget>,
    show_live: bool,
    sessions: Vec<Arc<ProfileReport>>,
    bundle: String,
    processes: Option<(String, Arc<[DeviceProcessInfo]>)>,
    selected: Option<(String, DeviceProcessInfo)>,
    busy: bool,
    report: Option<Arc<ProfileReport>>,
    history: snapshots::History,
    download: Option<Arc<std::sync::atomic::AtomicBool>>,
    error: Option<SharedString>,
    inspector_node: Option<UiInspectorNode>,
    compare: Option<usize>,
}

fn state() -> Signal<State> {
    crate::projects::local::<State>()
}
/// Baseline report selected in the Sessions menu for multi-session comparison.
pub(super) fn compare_baseline() -> Option<Arc<ProfileReport>> {
    state().with(|s| {
        let index = s.compare?;
        let baseline = s.sessions.get(index)?.clone();
        if s.report.as_ref().is_some_and(|r| Arc::ptr_eq(r, &baseline)) {
            None
        } else {
            Some(baseline)
        }
    })
}
pub(super) fn set_compare(index: Option<usize>) {
    state().update(|s| s.compare = index);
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
fn reveal_profiler() {
    if !store::BottomTab::Profiler.visible() {
        store::select_bottom_stripe_tab(store::BottomTab::Profiler);
    }
}
fn quality_kind(rule: open_deveco_core::QualityRule) -> Option<Kind> {
    use open_deveco_core::QualityRule as Rule;
    match rule {
        Rule::ColdStartMs => Some(Kind::Launch),
        Rule::JankPercent | Rule::MainThreadMs | Rule::Freeze => Some(Kind::Frame),
        Rule::MemoryGrowthMiB | Rule::DecodedImageMiB => Some(Kind::Heap),
        Rule::BackgroundLockMs | Rule::FrequentTimer | Rule::FrequentLocation => Some(Kind::Energy),
        _ => None,
    }
}

pub(crate) fn quality_has_profiler(rule: open_deveco_core::QualityRule) -> bool {
    quality_kind(rule).is_some()
}

/// Open AppAnalyzer's matching profiler scene for a performance finding.
pub(crate) fn open_quality_rule(rule: open_deveco_core::QualityRule) -> bool {
    let Some(kind) = quality_kind(rule) else {
        return false;
    };
    reveal_profiler();
    select_kind(kind);
    true
}

/// Show an ArkUI Inspector node inside the Profiler tool window.
pub(crate) fn show_inspector_node(node: UiInspectorNode) {
    reveal_profiler();
    state().update(|s| {
        s.inspector_node = Some(node);
        s.error = None;
    });
}
/// Open the Heap snapshot view focused on an Inspector node's memory source.
pub(crate) fn inspect_inspector_memory(node: UiInspectorNode) {
    reveal_profiler();
    state().update(|s| {
        s.kind = Some(Kind::Heap);
        s.inspector_node = Some(node.clone());
        s.error = None;
    });
    charts::focus_inspector_memory(&node);
}
fn inspector_node_detail() -> impl IntoElement {
    let Some(node) = state().with(|s| s.inspector_node.clone()) else {
        return view();
    };
    let mut summary = format!("{} · #{}", node.widget_type, node.id);
    if !node.text.trim().is_empty() {
        summary.push_str(&format!(" · {}", node.text));
    }
    let mut facts = format!("{} · depth {}", node.bounds, node.depth);
    if let Some(bytes) = node.memory_bytes {
        facts.push_str(&format!(" · {bytes} B"));
    }
    if let Some((width, height)) = node.pixel_map {
        facts.push_str(&format!(" · PixelMap {width}×{height}"));
    }
    view()
        .test_id("profiler.inspector-node")
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_0p5()
        .p_2()
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().card)
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(tr("panels.profiler_inspector_node"))
                        .flex_1()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| theme().ring),
                )
                .child(
                    crate::controls::icon_button(
                        Lucide::X,
                        tr("panels.profiler_clear_inspector_node"),
                        || false,
                        || state().update(|s| s.inspector_node = None),
                    )
                    .test_id("profiler.clear-inspector-node"),
                ),
        )
        .child(
            text(summary)
                .w_full()
                .truncate()
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
        .child(
            text(facts)
                .w_full()
                .truncate()
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        )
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
    StopMonitor,
    Import(Vec<PathBuf>),
    Pull(String, String, Arc<std::sync::atomic::AtomicBool>),
    Select(u64, bool),
    Cancel,
}
enum ResultView {
    Started(ProfileTarget),
    Report(Arc<ProfileReport>),
    Heap(snapshots::History, Arc<ProfileReport>),
    Canceled,
}

struct CollectContext {
    invalid: String,
    snapshot: String,
    active_bundle: String,
    no_data: String,
}

fn collect(
    profiler: &dyn ProfilerService,
    action: Action,
    device: &dyn open_deveco_core::DeviceService,
    mut history: snapshots::History,
    ctx: CollectContext,
) -> CoreResult<ResultView> {
    let (captured_device, captured_bundle, report) = match action {
        Action::StopMonitor => (String::new(), String::new(), profiler.stop_monitor()?),
        Action::Import(paths) => return history.load(profiler, paths, &ctx.invalid, &ctx.no_data),
        Action::Select(id, compare) => {
            history.select(id, compare);
            return history.display(profiler, &ctx.no_data);
        }
        Action::Pull(id, bundle, cancel) => {
            let report = snapshots::fetch(device, profiler, &id, &bundle, &cancel)?;
            history.push_pulled(id, bundle, report);
            return history.display(profiler, &ctx.no_data);
        }
        Action::Cancel => {
            profiler.cancel_recording();
            return Ok(ResultView::Canceled);
        }
        request => {
            let (id, bundle_name) = match request {
                Action::Start(t) => {
                    profiler.start_target(t.clone())?;
                    if !matches!(t.kind, Kind::Heap | Kind::NativeAllocation) {
                        return Ok(ResultView::Started(t));
                    }
                    (t.device_id, t.bundle_name)
                }
                Action::Stop(id) => (id, ctx.active_bundle),
                _ => unreachable!(),
            };
            profiler.stop_capture(&id)?;
            let report = profiler
                .latest_report()
                .ok_or_else(|| open_deveco_core::CoreError::Internal(ctx.no_data.clone()))?;
            (id, bundle_name, report)
        }
    };
    if report.heap.is_some() {
        history.push_captured(ctx.snapshot, captured_device, captured_bundle, report);
        return history.display(profiler, &ctx.no_data);
    }
    Ok(ResultView::Report(Arc::new(report)))
}

fn heap_baselines() -> Vec<snapshots::SnapshotChoice> {
    state().with(|s| s.history.choices())
}
fn heap_baseline() -> Option<u64> {
    state().with(|s| s.history.baseline)
}
fn heap_active_snapshot() -> Option<snapshots::SnapshotChoice> {
    state().with(|s| s.history.active())
}
fn heap_locked() -> bool {
    locked()
}
fn compare_with(id: u64) {
    if !locked() {
        dispatch(Action::Select(id, true))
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
    let stop_monitor = matches!(action, Action::StopMonitor);
    let history = state().with_untracked(|s| s.history.clone());
    let ctx = CollectContext {
        invalid: nsh_core::t!("profile_view.import_limit"),
        snapshot: nsh_core::t!("profile_view.snapshot"),
        active_bundle: bundle(),
        no_data: nsh_core::t!("failures.profile"),
    };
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
                ctx,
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
                if stop_monitor {
                    s.monitor = None;
                }
                s.show_live = false;
                match outcome {
                    Ok(ResultView::Started(t)) if t.kind == Kind::Realtime => {
                        s.monitor = Some(t);
                        s.show_live = true;
                        s.report = None;
                    }
                    Ok(ResultView::Started(t)) => {
                        s.target = Some(t);
                        s.report = None;
                    }
                    Ok(ResultView::Report(report)) => {
                        sessions::remember(s, report);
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
    if crate::companion::needs_node() {
        return;
    }
    if let Some(id) = state().with_untracked(|s| s.target.as_ref().map(|t| t.device_id.clone())) {
        dispatch(Action::Stop(id));
        return;
    }
    let kind = profiler_kind();
    if kind == Kind::Realtime && state().with_untracked(|s| s.monitor.is_some()) {
        dispatch(Action::StopMonitor);
        return;
    }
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
                    "insight",
                    "htrace",
                    "pftrace",
                    "perfetto-trace",
                    "heapprofile",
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
    if kind == Kind::Realtime
        && state().with_untracked(|s| s.show_live && !s.busy && s.monitor.is_some())
    {
        let monitor = app_services().profiler.live_monitor();
        if let Some(last) = monitor.last() {
            let duration_ms = last.time_ms.ceil() as u64;
            state().update(|s| {
                s.report = Some(Arc::new(ProfileReport {
                    kind: Some(Kind::Realtime),
                    duration_ms,
                    monitor,
                    ..Default::default()
                }))
            });
        }
        return;
    }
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
        s.show_live = kind == Kind::Realtime && s.monitor.is_some();
        s.error = None;
        s.processes = None;
    });
    if kind == Kind::Realtime {
        update_live();
    }
}

// Keep the category order of the desktop profiler and only offer collectors
// provided by this host.
const SCENES: &[(Kind, &str, Lucide)] = &[
    (Kind::Frame, "panels.profiler_frame", Lucide::LayoutGrid),
    (Kind::Launch, "panels.profiler_launch", Lucide::Rocket),
    (Kind::Heap, "profile_view.snapshot", Lucide::Camera),
    (Kind::Memory, "panels.profiler_memory", Lucide::MemoryStick),
    (Kind::Allocation, "profile_view.allocation", Lucide::Layers),
    (
        Kind::NativeAllocation,
        "profile_view.native_allocation",
        Lucide::Layers,
    ),
    (Kind::Energy, "energy_view.title", Lucide::BatteryCharging),
    (Kind::Network, "panels.profiler_network", Lucide::Globe),
    (Kind::Trace, "panels.profiler_trace", Lucide::Clock),
    (Kind::TraceCpu, "profile_view.joint", Lucide::Activity),
    (Kind::Cpu, "panels.profiler_cpu", Lucide::Cpu),
    (
        Kind::NativeCpu,
        "panels.profiler_native",
        Lucide::SquareCode,
    ),
    (Kind::NativeDwarf, "profile_view.dwarf", Lucide::SquareCode),
];

fn scenes() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .gap_1()
                .children(SCENES.iter().map(|&(kind, key, icon)| {
                    let selected = move || profiler_kind() == kind;
                    button()
                        .test_id(key)
                        .w(relative(0.48))
                        .min_w(px(85.))
                        .h(px(31.))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .px_1()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(move || {
                            if selected() {
                                theme().primary
                            } else {
                                theme().border
                            }
                        })
                        .bg(move || {
                            if selected() {
                                theme().accent
                            } else {
                                theme().background
                            }
                        })
                        .accessibility_label(tr(key))
                        .tooltip(crate::controls::hint_tooltip(tr(key)))
                        .selected(selected)
                        .disabled(locked)
                        .on_press(move || select_kind(kind))
                        .child(crate::controls::lucide_icon(icon, 16., move || {
                            color(if selected() {
                                theme().primary
                            } else {
                                theme().muted_foreground
                            })
                        }))
                        .child(
                            text(tr(key))
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.))
                                .text_color(|| theme().foreground),
                        )
                        .into_element()
                })),
        )
        .child(
            text(|| {
                tr(match profiler_kind() {
                    Kind::Heap => "panels.profiler_heap_help",
                    Kind::Network => "profile_view.network_help",
                    Kind::Energy => "energy_view.help",
                    Kind::Launch => "panels.profiler_launch_help",
                    Kind::Realtime => "profile_view.monitor_hint",
                    Kind::NativeAllocation => "profile_view.native_hint",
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
    } else if locked()
        || (profiler_kind() == Kind::Realtime && state().with(|s| s.monitor.is_some()))
    {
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
        .child(
            scope_chip(
                tr("panels.profiler_realtime"),
                || profiler_kind() == Kind::Realtime,
                || select_kind(Kind::Realtime),
            )
            .test_id("profiler.realtime")
            .disabled(locked),
        )
        .child(when(
            || state().with(|s| s.monitor.is_some()),
            || {
                secondary_icon_button(Lucide::Square, tr("profile_view.stop_monitor"), || {
                    dispatch(Action::StopMonitor)
                })
                .disabled(locked)
            },
        ))
        .child(
            secondary_icon_button(Lucide::LayoutGrid, tr("profile_view.scenarios"), || {
                if locked() {
                    return;
                }
                charts::clear_chart();
                state().update(|s| {
                    s.report = None;
                    s.history = Default::default();
                    s.compare = None;
                });
            })
            .test_id("profiler.scenarios")
            .disabled(locked),
        )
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
                            } else if locked()
                                || (profiler_kind() == Kind::Realtime
                                    && state().with(|s| s.monitor.is_some()))
                            {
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
        .child(when(
            || {
                profiler_kind() == Kind::Network
                    || state().with(|s| s.report.is_some() || s.target.is_some())
            },
            scenes,
        ))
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

#[cfg(test)]
pub(super) fn gallery_test_panel() -> impl IntoElement {
    view()
        .flex_col()
        .child(gallery::panel())
        .child(text(|| format!("selected={:?}", profiler_kind())))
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
        .child(sessions::toolbar())
        .child(when(
            || state().with(|s| s.inspector_node.is_some()),
            inspector_node_detail,
        ))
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
        } else if target.is_some() {
            content = content.child(
                view()
                    .test_id("profiler-recording")
                    .w_full()
                    .min_h(px(120.))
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
                        text(tr("panels.profiler_recording"))
                            .text_center()
                            .text_size(px(14.))
                            .text_color(|| theme().foreground),
                    ),
            )
        } else {
            content = content.child(gallery::panel())
        }
        content.into_element()
    })
}

#[cfg(test)]
mod quality_tests {
    use super::*;
    use open_deveco_core::QualityRule as Rule;

    #[test]
    fn performance_rules_map_to_matching_profiler_scenes() {
        assert_eq!(quality_kind(Rule::ColdStartMs), Some(Kind::Launch));
        assert_eq!(quality_kind(Rule::JankPercent), Some(Kind::Frame));
        assert_eq!(quality_kind(Rule::MainThreadMs), Some(Kind::Frame));
        assert_eq!(quality_kind(Rule::MemoryGrowthMiB), Some(Kind::Heap));
        assert_eq!(quality_kind(Rule::BackgroundLockMs), Some(Kind::Energy));
        assert_eq!(quality_kind(Rule::Touch), None);
        assert!(quality_has_profiler(Rule::Freeze));
        assert!(!quality_has_profiler(Rule::Debuggable));
    }

    #[test]
    fn profiler_renders_plugin_analyzer_findings_and_lane() -> Result<(), String> {
        use nsh_engine::{EngineConfig, Points, Size};
        use nsh_testing::Headless;

        #[component]
        fn PluginAnalysisHarness() -> impl IntoElement {
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            state().update(|s| {
                s.kind = Some(Kind::Frame);
                s.report = Some(Arc::new(open_deveco_core::ProfileReport {
                    kind: Some(Kind::Frame),
                    duration_ms: 42,
                    plugin_analyses: vec![open_deveco_core::plugin::PluginProfilerAnalysis {
                        analyzer_id: "jank.ext".into(),
                        plugin_id: "jank".into(),
                        title: "Jank Analyzer".into(),
                        lane_name: "Custom Frame Lane".into(),
                        summary: "1 frame exceeded budget".into(),
                        points: Vec::new(),
                        findings: vec![open_deveco_core::plugin::PluginProfilerFinding {
                            severity: "warning".into(),
                            title: "Slow build()".into(),
                            detail: "28.4ms > 16.6ms".into(),
                            symbol: None,
                            duration_ms: Some(28.4),
                        }],
                    }],
                    ..Default::default()
                }));
            });
            super::super::profiler_body()
        }

        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(960.0), Points(640.0)),
            ..EngineConfig::new(nsh_testing::windowed_root::<PluginAnalysisHarness>())
        })
        .unwrap();
        app.wait_for("id:profiler.plugin-analyses")?;
        app.wait_for("Custom Frame Lane · 1 frame exceeded budget")?;
        app.wait_for("[warning] Slow build(): 28.4ms > 16.6ms")?;
        Ok(())
    }
}
