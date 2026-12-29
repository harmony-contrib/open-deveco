//! NSH plot primitives and transient view state. The backend supplies all
//! sampling, timing, dominance and cost calculations.
#[path = "energy.rs"]
mod energy;
#[path = "heap.rs"]
mod heap;
#[path = "lanes.rs"]
mod lanes;
use super::super::time;
use crate::{
    controls::{
        button, context_menu_action, hint_tooltip, scope_chip, secondary_button, text_field,
        with_context_menu,
    },
    i18n::{tr, tr_string},
    store,
};
use nsh_base::theme;
use nsh_core::{PressEvent, WheelEvent, prelude::*};
use open_deveco_core::{
    FlameNode, LaunchStage, ProfilePoint, ProfileReport, ProfileSampleKind as Kind, UiInspectorNode,
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[derive(Clone, Copy, Default, PartialEq)]
enum Mode {
    #[default]
    Plot,
    Tree,
    Callers,
}

#[derive(Default, Clone)]
struct Options {
    high_rate: bool,
    query: String,
    expanded: HashSet<usize>,
    mode: Mode,
    pages: usize,
    range_filter: bool,
    focus_node: Option<usize>,
}

// Cursor changes must leave the focused chart and its scroll position intact.
// Only Options controls the report's layout and the dynamic plot subtree.
#[derive(Default, Clone)]
struct ChartSelection {
    active_node: Option<usize>,
    selected: Option<String>,
    energy_time: Option<f64>,
}

fn selection() -> Signal<ChartSelection> {
    crate::projects::local::<ChartSelection>()
}
fn options() -> Signal<Options> {
    crate::projects::local::<Options>()
}
pub(super) fn reset() {
    clear_chart();
    heap::reset();
}
pub(super) fn clear_chart() {
    options().set(Options::default());
    selection().set(ChartSelection::default());
    time::reset();
}
pub(super) fn active_window() -> Option<(f64, f64)> {
    time::range()
}
pub(super) fn focus_inspector_memory(node: &UiInspectorNode) {
    heap::focus_inspector_memory(node);
}
fn clear_brush() {
    options().update(|s| s.range_filter = false);
    time::clear_range();
}
fn range_symbols(r: &ProfileReport, window: (f64, f64)) -> Option<HashSet<String>> {
    let symbols: HashSet<String> = r
        .spans
        .iter()
        .filter(|s| overlaps_window(s.start_ms, s.duration_ms, Some(window)))
        .map(|s| s.name.clone())
        .collect();
    (!symbols.is_empty()).then_some(symbols)
}
fn jump_to_profile(window: (f64, f64)) {
    time::set_range(Some(window));
    options().update(|s| {
        s.range_filter = true;
        s.mode = Mode::Tree;
        s.pages = 0;
        s.query.clear();
        s.expanded.clear();
    });
    selection().update(|s| {
        s.selected = Some(format!(
            "{}: {:.1}–{:.1} ms",
            nsh_core::t!("panels.profiler_time_window"),
            window.0,
            window.1
        ));
    });
}
fn profile_jump_menu(window: (f64, f64), range: Option<(f64, f64)>) -> Vec<AnyElement> {
    vec![
        context_menu_action(
            None,
            tr("panels.profiler_call_stack_jump"),
            None,
            || false,
            move || jump_to_profile(window),
        )
        .into_element(),
        context_menu_action(
            None,
            tr("panels.profiler_trace_jump"),
            None,
            || false,
            move || jump_to_profile(window),
        )
        .into_element(),
        context_menu_action(
            None,
            tr("panels.profiler_trace_range_jump"),
            None,
            move || range.is_none(),
            move || {
                if let Some(window) = range {
                    jump_to_profile(window);
                }
            },
        )
        .into_element(),
        context_menu_action(
            None,
            tr("panels.profiler_analyze_window"),
            None,
            move || range.is_none(),
            move || {
                if let Some(window) = range {
                    jump_to_profile(window);
                }
            },
        )
        .into_element(),
        context_menu_action(
            Some(crate::icons::Lucide::Bot),
            tr("panels.profiler_ask_ai"),
            None,
            || false,
            move || {
                ask_ai_optimize(format!(
                    "Profiler time window {:.1}–{:.1} ms",
                    window.0, window.1
                ))
            },
        )
        .into_element(),
    ]
}
fn call_stack(r: &ProfileReport, index: usize) -> String {
    let mut stack = Vec::new();
    let mut cursor = Some(index);
    while let Some(i) = cursor {
        if stack.len() > r.flame_nodes.len() {
            break;
        }
        let Some(node) = r.flame_nodes.get(i) else {
            break;
        };
        let location = match node.line {
            Some(line) if !node.module_name.is_empty() => format!("{}:{line}", node.module_name),
            Some(line) => format!(":{line}"),
            None => node.module_name.clone(),
        };
        stack.push(format!("{} ({location})", node.symbol));
        cursor = node.parent;
    }
    stack.join("\n")
}
fn ask_ai_optimize(detail: String) {
    store::select_right_stripe_tab(store::RightPanelTab::Assistant);
    store::ai::chat().update(|c| {
        c.task = open_deveco_core::ai::Task::Ask;
        c.prompt = format!("Optimize this profiler hotspot:\n{detail}");
    });
}
fn flame_node_menu(r: Arc<ProfileReport>, index: usize, label: String) -> Vec<AnyElement> {
    let Some(node) = r.flame_nodes.get(index) else {
        return Vec::new();
    };
    let module = node.module_name.clone();
    let focus_label = label.clone();
    let stack_report = r.clone();
    let source_report = r.clone();
    let source_label = label.clone();
    let module_for_action = module.clone();
    let module_empty = module.is_empty();
    let prompt = format!("{} · {}", node.symbol, metrics(node, cost(&r)));
    vec![
        context_menu_action(
            Some(crate::icons::Lucide::Crosshair),
            tr("panels.profiler_focus_flame"),
            None,
            || false,
            move || {
                options().update(|s| {
                    s.mode = Mode::Plot;
                    s.focus_node = Some(index);
                    s.pages = 0;
                });
                select_node(index, &focus_label);
            },
        )
        .into_element(),
        context_menu_action(
            Some(crate::icons::Lucide::Copy),
            tr("panels.profiler_copy_stack"),
            None,
            || false,
            move || {
                store::copy_text_to_clipboard("Call Stack", call_stack(&stack_report, index));
            },
        )
        .into_element(),
        context_menu_action(
            Some(crate::icons::Lucide::FileCode),
            tr("panels.profiler_jump_source"),
            None,
            || false,
            move || source(&source_report.flame_nodes[index], &source_label),
        )
        .into_element(),
        context_menu_action(
            Some(crate::icons::Lucide::Funnel),
            tr("panels.profiler_filter_module"),
            None,
            move || module_empty,
            move || {
                options().update(|s| {
                    s.query = module_for_action.clone();
                    s.pages = 0;
                });
            },
        )
        .into_element(),
        context_menu_action(
            Some(crate::icons::Lucide::Bot),
            tr("panels.profiler_ask_ai"),
            None,
            || false,
            move || ask_ai_optimize(prompt.clone()),
        )
        .into_element(),
    ]
}
fn window_from_drag(start_x: f32, end_x: f32, width: f32, duration_ms: f64) -> Option<(f64, f64)> {
    if width <= 0. || duration_ms <= 0. || (end_x - start_x).abs() < 4. {
        return None;
    }
    let a = (start_x.min(end_x) / width).clamp(0., 1.) as f64 * duration_ms;
    let b = (start_x.max(end_x) / width).clamp(0., 1.) as f64 * duration_ms;
    (b > a).then_some((a, b))
}
fn overlaps_window(start_ms: f64, duration_ms: f64, window: Option<(f64, f64)>) -> bool {
    let Some((t0, t1)) = window else {
        return true;
    };
    let end_ms = start_ms + duration_ms.max(0.);
    end_ms >= t0 && start_ms <= t1
}
fn point_in_window(time_ms: f64, window: Option<(f64, f64)>) -> bool {
    match window {
        None => true,
        Some((t0, t1)) => time_ms >= t0 && time_ms <= t1,
    }
}
fn chart_keys(host: ElementRef, keys: &'static [&'static str], handle: impl Fn(&str) + 'static) {
    use nsh_core::element::{KeyOptions, on_key_with};
    let focused = signal(false);
    host.on_focus_in(move || focused.set(true));
    host.on_focus_out(move || focused.set(false));
    let handle = stored(handle);
    effect(move || {
        if focused.get() {
            for &key in keys {
                on_key_with(
                    key,
                    KeyOptions {
                        for_focus: true,
                        repeat: !matches!(key, "enter" | "escape"),
                        ..Default::default()
                    },
                    move |_| handle.with(|f| f(key)),
                );
            }
        }
    });
}

fn next_flame_node(
    r: &ProfileReport,
    current: Option<usize>,
    key: &str,
    visible: impl Fn(&usize) -> bool,
) -> Option<usize> {
    let cur = current.or_else(|| r.flame_roots.iter().copied().find(&visible))?;
    let node = r.flame_nodes.get(cur)?;
    // The root is at the bottom. Skip frames that rounded below a pixel,
    // and do not leave the focused subtree when navigating its root.
    match key {
        "down" => node.parent.filter(visible),
        "up" => node.children.iter().copied().find(visible),
        "left" | "right" => {
            let siblings: &[usize] = match node.parent {
                Some(p) => &r.flame_nodes.get(p)?.children,
                None => &r.flame_roots,
            };
            let pos = siblings.iter().position(|&idx| idx == cur)?;
            if key == "left" {
                siblings[..pos].iter().rev().copied().find(visible)
            } else {
                siblings[pos + 1..].iter().copied().find(visible)
            }
        }
        _ => None,
    }
}
fn zoom_subtree(index: usize, label: &str, host: ElementRef) {
    if options().with_untracked(|s| s.focus_node != Some(index)) {
        options().update(|s| s.focus_node = Some(index));
    }
    select_node(index, label);
    crate::projects::after_render(move || host.focus());
}
fn select_node(index: usize, label: &str) {
    selection().update(|s| {
        s.active_node = Some(index);
        s.selected = Some(label.into());
    });
}
fn reset_focus(host: ElementRef) {
    options().update(|s| s.focus_node = None);
    crate::projects::after_render(move || host.focus());
}
fn focus_chain(r: &ProfileReport, focus: usize) -> Vec<(usize, String)> {
    let mut chain = Vec::new();
    let mut cursor = Some(focus);
    while let Some(idx) = cursor {
        let Some(node) = r.flame_nodes.get(idx) else {
            break;
        };
        chain.push((idx, node.symbol.clone()));
        cursor = node.parent;
    }
    chain.reverse();
    chain
}
fn select(label: &str) {
    selection().update(|s| s.selected = Some(label.into()));
}
fn source(n: &FlameNode, label: &str) {
    select(label);
    if !n.module_name.is_empty()
        && n.module_name != "runtime"
        && !store::open_profile_source(&n.module_name, n.line.unwrap_or(1), n.column.unwrap_or(1))
    {
        super::error(tr("panels.profiler_source_missing")());
    }
}
fn toggle(key: usize) {
    options().update(|s| {
        if !s.expanded.remove(&key) {
            s.expanded.insert(key);
        }
    })
}
fn mode(label: &'static str, m: Mode) -> impl IntoElement {
    scope_chip(
        tr(label),
        move || options().with(|o| o.mode == m),
        move || {
            options().update(|s| {
                s.mode = m;
                s.expanded.clear();
                s.pages = 0;
            });
            selection().set(ChartSelection::default());
        },
    )
}
fn scale() -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .child(
            secondary_button("−", time::zoom_out)
                .test_id("profiler.zoom-out")
                .disabled(|| time::zoom() == 0),
        )
        .child(scope_chip(
            || -> SharedString { format!("{}×", 1 << time::zoom()).into() },
            || false,
            time::reset_zoom,
        ))
        .child(
            secondary_button("+", time::zoom_in)
                .test_id("profiler.zoom-in")
                .disabled(|| time::zoom() == 6),
        )
}

fn summary(r: &ProfileReport, kind: Kind) -> (usize, f64, f64, usize) {
    let samples = if !r.timeline.is_empty() {
        r.timeline.len()
    } else {
        r.monitor.len()
    };
    let peak = if !r.timeline.is_empty() {
        r.timeline.iter().map(|p| p.value).fold(0., f64::max)
    } else {
        r.monitor.iter().filter_map(|s| s.fps).fold(0., f64::max)
    };
    let average = if !r.timeline.is_empty() {
        let sum: f64 = r.timeline.iter().map(|p| p.value).sum();
        sum / r.timeline.len().max(1) as f64
    } else {
        r.monitor.iter().filter_map(|s| s.fps).sum::<f64>() / r.monitor.len().max(1) as f64
    };
    let slow = if kind == Kind::Realtime || r.frames.is_empty() {
        0
    } else {
        r.frames
            .iter()
            .filter(|f| f.duration_ms > budget(false))
            .count()
    };
    (samples, peak, average, slow)
}

fn comparison_banner(
    current: &ProfileReport,
    kind: Kind,
    baseline: &ProfileReport,
) -> impl IntoElement {
    let (samples, peak, average, slow) = summary(current, kind);
    let (base_samples, base_peak, base_average, base_slow) = summary(baseline, Kind::Frame);
    let delta = |a: f64, b: f64| format!("{a:.2} ({:+.2})", a - b);
    text(format!(
        "{} · {} ms ({:+} ms) · {} {:.0}% · {} {} · {} {} · {} {}",
        tr("profile_view.compare_summary")(),
        current.duration_ms,
        current.duration_ms as i64 - baseline.duration_ms as i64,
        tr("profile_view.samples")(),
        samples as i64 - base_samples as i64,
        tr("profile_view.peak")(),
        delta(peak, base_peak),
        tr("profile_view.slow_frames")(),
        slow as i64 - base_slow as i64,
        tr("profile_view.average")(),
        delta(average, base_average)
    ))
    .test_id("profiler.compare-summary")
    .w_full()
    .text_size(px(11.))
    .text_color(|| theme().ring)
}

pub(super) fn report(r: Arc<ProfileReport>, kind: Kind) -> impl IntoElement {
    let cpu = !r.flame_nodes.is_empty();
    if kind == Kind::Heap && r.heap.is_some() {
        return heap::panel(r).into_element();
    }
    let mut controls = view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1();
    if cpu {
        controls = controls
            .child(mode("panels.profiler_flame", Mode::Plot))
            .child(mode("panels.profiler_tree", Mode::Tree))
            .child(mode("panels.profiler_callers", Mode::Callers));
    } else if !r.frames.is_empty() {
        for high in [false, true] {
            controls = controls.child(scope_chip(
                if high { "120 Hz" } else { "60 Hz" },
                move || options().with(|s| s.high_rate == high),
                move || options().update(|s| s.high_rate = high),
            ));
        }
    }
    controls = controls.child(when(
        move || !cpu || options().with(|s| s.mode == Mode::Plot),
        scale,
    ));
    if cpu || !r.launch.is_empty() || !r.spans.is_empty() || !r.allocations.is_empty() {
        controls = controls.child(
            text_field()
                .test_id("profiler.search")
                .flex_1()
                .min_w(px(180.))
                .placeholder(tr_string("panels.profiler_search"))
                .value(|| options().with(|s| s.query.clone()))
                .on_change(|v: &str| {
                    options().update(|s| {
                        s.query = v.to_string();
                        s.pages = 0
                    })
                }),
        );
    }
    // Measure the unzoomed viewport so scrolling a zoomed plot cannot grow it.
    let viewport = signal(1_f32);
    let flame_host = element_ref();
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_1p5()
        .on_layout(move |bounds: &Bounds<Points>| viewport.set(bounds.size.width.0))
        .child(controls)
        .child(dynamic(|| {
            let Some((t0, t1)) = time::range() else {
                return view().into_element();
            };
            view()
                .test_id("profiler.range-summary")
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(
                    text(format!(
                        "{}: {t0:.1}–{t1:.1} ms (Δ {:.1} ms)",
                        tr("panels.profiler_time_window")(),
                        t1 - t0
                    ))
                    .text_size(px(11.))
                    .text_color(crate::theme::link),
                )
                .child(
                    secondary_button(tr("panels.profiler_clear_window"), clear_brush)
                        .test_id("profiler.clear-window"),
                )
                .into_element()
        }))
        .child(time::flags_bar())
        .child({
            let compare_source = r.clone();
            dynamic(move || {
                let Some(baseline) = super::compare_baseline() else {
                    return view().into_element();
                };
                comparison_banner(&compare_source, kind, &baseline).into_element()
            })
        })
        .child(when(
            || selection().with(|s| s.selected.is_some()),
            || {
                text(|| selection().with(|s| s.selected.clone().unwrap_or_default()))
                    .test_id("profiler.selection")
                    .text_size(px(11.))
                    .text_color(|| theme().ring)
                    .w_full()
            },
        ))
        .child(dynamic(move || {
            let s = options().get();
            let window = time::range();
            let width = viewport.get().max(1.) * (1 << time::zoom()) as f32;
            if kind == Kind::Energy {
                return energy::panel(r.clone(), width).into_element();
            }
            let mut out = view().w_full().flex_col().gap_1();
            let mut rows = Rows::new(&r, &s);
            out = out.child(caption(format!("{} ms", r.duration_ms)));
            if !r.monitor.is_empty() {
                out = out.child(lanes::monitor(&r, width, window));
            }
            if !r.allocations.is_empty() {
                out = out.child(lanes::allocations(&r, &s));
            }
            if cpu {
                match s.mode {
                    Mode::Plot => {
                        out = out.child(flame(r.clone(), width, &s.query, s.focus_node, flame_host))
                    }
                    Mode::Tree => tree(&mut rows, r.clone()),
                    Mode::Callers => callers(&mut rows, r.clone()),
                }
            }
            if !r.timeline.is_empty() || !r.launch.is_empty() || !r.spans.is_empty() {
                out = out.child(timeline_and_lanes(
                    r.clone(),
                    kind,
                    width,
                    s.high_rate,
                    window,
                    &s.query,
                ));
            }
            if !r.plugin_analyses.is_empty() {
                let mut panel = view()
                    .test_id("profiler.plugin-analyses")
                    .w_full()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(|| theme().border)
                    .bg(|| theme().card)
                    .child(
                        text(tr("panels.profiler_plugin_analyzers"))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(|| theme().ring),
                    );
                for analysis in &r.plugin_analyses {
                    panel = panel.child(
                        text(format!("{} · {}", analysis.lane_name, analysis.summary))
                            .text_size(px(11.))
                            .text_color(|| theme().foreground),
                    );
                    for finding in &analysis.findings {
                        panel = panel.child(
                            text(format!(
                                "[{}] {}: {}",
                                finding.severity, finding.title, finding.detail
                            ))
                            .text_size(px(10.5))
                            .text_color(|| theme().muted_foreground),
                        );
                    }
                }
                out = out.child(panel);
            }
            out.child(rows.finish()).into_element()
        }))
        .into_element()
}
fn caption(label: String) -> impl IntoElement {
    text(label)
        .text_size(px(11.))
        .w_full()
        .min_w(px(0.))
        .text_color(|| theme().muted_foreground)
}
fn plot(width: f32, height: f32, bars: View) -> impl IntoElement {
    scroll().horizontal().w_full().h(px(height + 10.)).child(
        bars.relative()
            .flex_shrink_0()
            .w(px(width))
            .h(px(height))
            .bg(|| theme().muted)
            .overflow_hidden(),
    )
}

fn metrics(n: &FlameNode, total: f64) -> String {
    let own = nsh_core::t!("panels.profiler_self");
    let all = nsh_core::t!("panels.profiler_total");
    format!(
        "{own} {:.2} ms · {all} {:.2} ms · {:.1}%",
        n.self_ms,
        n.total_ms,
        n.total_ms * 100. / total.max(f64::EPSILON)
    )
}
fn describe(n: &FlameNode, total: f64) -> String {
    let location = match n.line {
        Some(l) => format!("{}:{l}", n.module_name),
        None => n.module_name.clone(),
    };
    format!("{}  {location}\n{}", n.symbol, metrics(n, total))
}
fn cost(r: &ProfileReport) -> f64 {
    r.flame_roots
        .iter()
        .map(|&i| r.flame_nodes[i].total_ms)
        .sum()
}

#[derive(Debug, PartialEq)]
struct Block {
    index: usize,
    depth: usize,
    left: f32,
    width: f32,
}
#[cfg(test)]
fn layout(r: &ProfileReport, width: f32) -> Vec<Block> {
    layout_from(r, None, width)
}
fn layout_from(r: &ProfileReport, focus: Option<usize>, width: f32) -> Vec<Block> {
    let roots: Vec<usize> = match focus.filter(|&i| i < r.flame_nodes.len()) {
        Some(idx) => vec![idx],
        None => r.flame_roots.clone(),
    };
    let total: f64 = roots.iter().map(|&i| r.flame_nodes[i].total_ms).sum();
    if total <= 0. {
        return Vec::new();
    }
    let mut stack = vec![];
    let mut x = 0.;
    for root in roots {
        stack.push((root, 0, x));
        x += r.flame_nodes[root].total_ms;
    }
    let mut blocks = vec![];
    while let Some((i, depth, left)) = stack.pop() {
        let n = &r.flame_nodes[i];
        let w = (n.total_ms / total * f64::from(width)) as f32;
        if w < 1. {
            continue;
        }
        blocks.push(Block {
            index: i,
            depth,
            left: (left / total * f64::from(width)) as f32,
            width: w,
        });
        let mut cursor = left;
        for &child in &n.children {
            stack.push((child, depth + 1, cursor));
            cursor += r.flame_nodes[child].total_ms;
        }
    }
    blocks
}
const MAX_FLAME_BLOCKS: usize = 1200;

fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return false;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let h = haystack.as_bytes();
        let n = needle_lower.as_bytes();
        return h.len() >= n.len() && h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
    }
    haystack.to_lowercase().contains(needle_lower)
}

fn flame(
    r: Arc<ProfileReport>,
    width: f32,
    query: &str,
    focus: Option<usize>,
    host: ElementRef,
) -> impl IntoElement {
    let mut blocks = layout_from(&r, focus, width);
    let total_blocks = blocks.len();
    if blocks.len() > MAX_FLAME_BLOCKS {
        blocks.sort_by(|a, b| {
            b.width
                .total_cmp(&a.width)
                .then_with(|| a.depth.cmp(&b.depth))
        });
        blocks.truncate(MAX_FLAME_BLOCKS);
    }
    let truncated = total_blocks.saturating_sub(blocks.len());
    let levels = 1 + blocks.iter().map(|n| n.depth).max().unwrap_or(0);
    let total = focus
        .and_then(|i| r.flame_nodes.get(i))
        .map(|n| n.total_ms)
        .unwrap_or_else(|| cost(&r));
    let mut canvas = view().test_id("profile-flame-canvas");
    let mut targets = HashMap::with_capacity(blocks.len());
    let q = query.to_lowercase();
    for Block {
        index: i,
        depth,
        left,
        width: w,
    } in blocks
    {
        let n = &r.flame_nodes[i];
        let report_click = r.clone();
        let report_menu = r.clone();
        let label = describe(n, total);
        let label_menu = label.clone();
        let matched = !q.is_empty() && contains_ignore_case(&n.symbol, &q);
        let is_active = move || selection().with(|s| s.active_node == Some(i));
        let shade = (i + depth * 3) % 13;
        let show_symbol = w > 18.;
        let anchor = element_ref();
        targets.insert(i, (anchor, show_symbol));
        if show_symbol {
            let focus_label = label.clone();
            anchor.on_focus_in(move || {
                select_node(i, &focus_label);
                anchor.reveal(Default::default());
            });
        }
        let block_btn = view()
            .element_ref(&anchor)
            .size_full()
            .test_id(&format!("profile-flame-{i}"))
            .role(AccessibilityRole::Button)
            .accessible(true)
            .label(label.clone())
            .accessibility_state(move || AccessibilityState {
                selected: is_active(),
                ..Default::default()
            })
            .focusable(show_symbol)
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .overflow_hidden()
            .bg(move || crate::theme::flame(matched, shade))
            .style_when(is_active, |b| {
                b.border_1().border_color(|| theme().foreground)
            })
            .hover(|s| s.bg(|| color(crate::theme::role("chart-hover"))))
            .tooltip(hint_tooltip(SharedString::from(label.clone())))
            .on_press(move |e: &PressEvent| {
                if e.clicks != 1 {
                    source(&report_click.flame_nodes[i], &label);
                } else {
                    zoom_subtree(i, &label, host);
                }
            })
            .when(show_symbol, |v| {
                v.child(
                    text(n.symbol.clone())
                        .truncate()
                        .w_full()
                        .px_1()
                        .text_size(px(10.))
                        .text_color(|| color(crate::theme::role("chart-ink"))),
                )
            });
        let report_src = report_menu.clone();
        let label_zoom = label_menu.clone();
        // The context menu owns its trigger ref. Keep keyboard focus on the
        // inner block so Tab and Return address the same frame.
        canvas = canvas.child(with_context_menu(
            view()
                .absolute()
                .left(px(left))
                .top(px((levels - depth - 1) as f32 * 20.))
                .w(px((w - 0.6).max(1.)))
                .h(px(19.))
                .child(block_btn),
            [
                context_menu_action(
                    None,
                    tr("panels.profiler_zoom_subtree"),
                    None,
                    || false,
                    move || zoom_subtree(i, &label_zoom, host),
                )
                .into_element(),
                context_menu_action(
                    None,
                    tr("panels.inspector_locate_source"),
                    None,
                    || false,
                    move || source(&report_src.flame_nodes[i], &label_menu),
                )
                .into_element(),
                context_menu_action(
                    None,
                    tr("panels.profiler_reset_zoom"),
                    None,
                    move || focus.is_none(),
                    move || reset_focus(host),
                )
                .into_element(),
            ],
        ));
    }
    if truncated > 0 {
        canvas = canvas.child(
            view()
                .test_id("profile-flame-truncated")
                .absolute()
                .right(px(4.))
                .top(px(2.))
                .px_1p5()
                .py_0p5()
                .rounded(px(3.))
                .bg(|| theme().muted)
                .child(
                    text(format!("+{truncated} hidden"))
                        .text_size(px(10.))
                        .text_color(|| theme().muted_foreground),
                ),
        );
    }
    let key_report = r.clone();
    chart_keys(
        host,
        &["up", "down", "left", "right", "enter", "escape"],
        move |key| {
            let current = selection()
                .with_untracked(|s| s.active_node)
                .filter(|idx| targets.contains_key(idx))
                .or(focus);
            match key {
                "enter" => {
                    if let Some(node) = current.and_then(|idx| key_report.flame_nodes.get(idx)) {
                        source(node, &describe(node, total));
                    }
                }
                "escape" if focus.is_some() => reset_focus(host),
                "up" | "down" | "left" | "right" => {
                    if let Some(next) =
                        next_flame_node(&key_report, current, key, |i| targets.contains_key(i))
                        && let Some(&(target, wide)) = targets.get(&next)
                    {
                        select_node(next, &describe(&key_report.flame_nodes[next], total));
                        if wide {
                            target.focus();
                        } else {
                            host.focus();
                        }
                        target.reveal(Default::default());
                    }
                }
                _ => {}
            }
        },
    );
    let mut wrap = view().w_full().flex_col().gap_1();
    if let Some(f) = focus {
        let mut crumb = view()
            .w_full()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_1();
        crumb = crumb.child(
            scope_chip(
                tr("panels.profiler_reset_zoom"),
                || false,
                move || reset_focus(host),
            )
            .test_id("profiler.reset-zoom"),
        );
        for (idx, sym) in focus_chain(&r, f) {
            let label = describe(&r.flame_nodes[idx], cost(&r));
            crumb = crumb
                .child(
                    text("›")
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(scope_chip(
                    SharedString::from(sym),
                    move || idx == f,
                    move || zoom_subtree(idx, &label, host),
                ));
        }
        wrap = wrap.child(crumb);
    }
    let plotted = plot(width, levels as f32 * 20., canvas);
    wrap.child(
        view()
            .w_full()
            .focusable(true)
            .label(tr("panels.profiler_flame"))
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .element_ref(&host)
            .on_wheel(move |e: &WheelEvent| {
                if e.modifiers.ctrl || e.modifiers.cmd {
                    time::zoom_by_wheel(e.delta.points(px(32.)).y.0);
                }
            })
            .child(plotted),
    )
}

struct Rows<'a> {
    s: &'a Options,
    query: String,
    symbols: Option<HashSet<String>>,
    count: usize,
    view: View,
}
impl<'a> Rows<'a> {
    fn new(report: &ProfileReport, s: &'a Options) -> Self {
        Self {
            s,
            query: s.query.to_lowercase(),
            symbols: if s.range_filter {
                time::range().and_then(|window| range_symbols(report, window))
            } else {
                None
            },
            count: 0,
            view: view().w_full().flex_col().gap_1(),
        }
    }
    fn matches(&self, name: &str) -> bool {
        (self.query.is_empty() || name.to_lowercase().contains(&self.query))
            && self
                .symbols
                .as_ref()
                .is_none_or(|symbols| symbols.contains(name))
    }
    fn more(&self) -> bool {
        self.count > (self.s.pages + 1) * 40
    }
    fn add(&mut self, row: impl IntoElement) {
        self.count += 1;
        if !self.more() {
            self.view = std::mem::replace(&mut self.view, view()).child(row);
        }
    }
    fn finish(self) -> View {
        if self.more() {
            self.view
                .child(secondary_button(tr("panels.profiler_more"), || {
                    options().update(|s| s.pages += 1)
                }))
        } else {
            self.view
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn row(
        &mut self,
        depth: usize,
        key: Option<usize>,
        title: String,
        info: String,
        open: impl Fn() + 'static,
        menu: Vec<AnyElement>,
        test_id: &str,
    ) {
        let mut line = view()
            .w_full()
            .min_w(px(0.))
            .pl(px(depth.min(7) as f32 * 11.))
            .flex_row()
            .items_center()
            .border_b_1()
            .border_color(|| theme().border);
        if let Some(id) = key {
            let mark = if self.s.expanded.contains(&id) {
                "▸"
            } else {
                "▾"
            };
            line = line.child(
                button()
                    .test_id(&format!("profiler.fold-{id}"))
                    .w(px(17.))
                    .accessibility_label(crate::controls::disclosure_label(title.clone()))
                    .expanded(Some(!self.s.expanded.contains(&id)))
                    .on_press(move || toggle(id))
                    .child(
                        text(mark)
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    ),
            );
        }
        let row = line.child(
            button()
                .test_id(test_id)
                .flex_1()
                .min_w(px(0.))
                .flex_col()
                .items_start()
                .py_1()
                .hover(|s| s.bg(|| theme().accent))
                .on_press(open)
                .child(
                    text(title)
                        .w_full()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                )
                .child(caption(info)),
        );
        if menu.is_empty() {
            self.add(row);
        } else {
            self.add(with_context_menu(row, menu));
        }
    }
}

fn tree(rows: &mut Rows<'_>, r: Arc<ProfileReport>) {
    let total = cost(&r);
    let mut stack: Vec<_> = r.flame_roots.iter().rev().map(|&i| (i, 0)).collect();
    while let Some((i, depth)) = stack.pop() {
        let n = &r.flame_nodes[i];
        if rows.matches(&n.symbol) {
            let label = describe(n, total);
            let report = r.clone();
            let menu = flame_node_menu(r.clone(), i, label.clone());
            rows.row(
                depth,
                (rows.query.is_empty() && !n.children.is_empty()).then_some(i),
                n.symbol.clone(),
                metrics(n, total),
                move || source(&report.flame_nodes[i], &label),
                menu,
                &format!("profiler-tree-{i}"),
            );
            if rows.more() {
                break;
            }
        }
        if !rows.s.expanded.contains(&i) || !rows.query.is_empty() {
            stack.extend(n.children.iter().rev().map(|&c| (c, depth + 1)));
        }
    }
}
fn callers(rows: &mut Rows<'_>, r: Arc<ProfileReport>) {
    let total = cost(&r);
    for (i, h) in r.hotspots.iter().enumerate() {
        if h.self_ms <= 0. || !rows.matches(&h.symbol) {
            continue;
        }
        let key = usize::MAX - i;
        let marker = if rows.s.expanded.contains(&key) {
            "▾"
        } else {
            "▸"
        };
        let own = nsh_core::t!("panels.profiler_self");
        let all = nsh_core::t!("panels.profiler_total");
        let menu = flame_node_menu(
            r.clone(),
            r.flame_nodes
                .iter()
                .position(|n| n.symbol == h.symbol)
                .unwrap_or(0),
            h.symbol.clone(),
        );
        rows.row(
            0,
            None,
            format!("{marker} {}", h.symbol),
            format!(
                "{own} {:.2} ms · {all} {:.2} ms · {:.1}%",
                h.self_ms, h.total_ms, h.percent
            ),
            move || toggle(key),
            menu,
            &format!("profiler-hotspot-{i}"),
        );
        if rows.more() {
            break;
        }
        if !rows.s.expanded.contains(&key) {
            continue;
        }
        for (idx, site) in r.flame_nodes.iter().enumerate() {
            if site.self_ms <= 0. || site.symbol != h.symbol || site.module_name != h.module_name {
                continue;
            }
            let mut cursor = Some(idx);
            let mut depth = 1;
            while let Some(j) = cursor {
                let n = &r.flame_nodes[j];
                let label = describe(n, total);
                let report = r.clone();
                let title = if depth == 1 {
                    format!("{}:{}", site.module_name, site.line.unwrap_or_default())
                } else {
                    format!("← {}", n.symbol)
                };
                let menu = flame_node_menu(report.clone(), j, label.clone());
                rows.row(
                    depth,
                    None,
                    title,
                    format!("{:.2} ms", site.self_ms),
                    move || source(&report.flame_nodes[j], &label),
                    menu,
                    &format!("profiler-caller-{idx}-{depth}"),
                );
                if rows.more() {
                    return;
                }
                cursor = n.parent;
                depth += 1;
            }
        }
    }
}

fn budget(high: bool) -> f64 {
    if high { 8.3 } else { 16.6 }
}
/// Coalesce samples that share a column by peak value so narrow views keep
/// isolated spikes visible. Zooming restores individual samples.
fn peaks(points: &[ProfilePoint], width: f32) -> Vec<(usize, ProfilePoint)> {
    let mut bins = vec![];
    let count = points.len().min((width / 3.) as usize).max(1);
    for (i, chunk) in points
        .chunks(points.len().div_ceil(count).max(1))
        .enumerate()
    {
        if let Some(&peak) = chunk.iter().max_by(|a, b| a.value.total_cmp(&b.value)) {
            bins.push((i, peak));
        }
    }
    bins
}
fn brush_interaction(
    bars: View,
    samples: Vec<(ElementRef, f32)>,
    drag: Signal<Option<(f32, f32)>>,
    width: f32,
    duration_ms: f64,
) -> View {
    use nsh_core::{TouchEvent, TouchPhase};
    // A touch keeps its original target. Convert a sample's local x to
    // chart coordinates once, then follow the pointer even outside the plot.
    let origin = stored((0_f32, 0_f32));
    let range = move |event: &ResponderEvent| {
        let (start, left) = origin.get();
        (start, (event.page.x.0 - left).clamp(0., width))
    };
    bars.on_touch(move |event: &TouchEvent| {
        if event.phase == TouchPhase::Start && event.points.len() == 1 {
            let point = &event.points[0];
            let offset = samples
                .iter()
                .find(|(bar, _)| bar.node() == Some(point.target))
                .map_or(0., |(_, offset)| *offset);
            let start = (offset + point.location.x.0).clamp(0., width);
            origin.replace((start, point.page.x.0 - start));
        }
    })
    .claim_touches(TouchClaim::on_move().ask(move |request: &ClaimRequest| {
        let gesture = request.event.gesture;
        if gesture.active_touches == 1 && gesture.delta.x.0.abs() >= 4. {
            request.claim();
        }
    }))
    .keep_touches(true)
    .on_responder_move(move |event: &ResponderEvent| drag.set(Some(range(event))))
    .on_responder_release(move |event: &ResponderEvent| {
        let (a, b) = range(event);
        drag.set(None);
        if let Some(interval) = window_from_drag(a, b, width, duration_ms) {
            time::set_range(Some(interval));
        }
    })
    .on_responder_terminate(move |_: &ResponderEvent| drag.set(None))
}

fn timeline_and_lanes(
    r: Arc<ProfileReport>,
    kind: Kind,
    width: f32,
    high: bool,
    window: Option<(f64, f64)>,
    query: &str,
) -> impl IntoElement {
    let unit = match kind {
        Kind::Memory => "PSS · MiB",
        Kind::Network => "KiB/s",
        _ => "ms",
    };
    let duration_ms = r.duration_ms.max(1) as f64;
    let limit = if r.frames.is_empty() {
        f64::INFINITY
    } else {
        budget(high)
    };
    let max = r.timeline.iter().map(|p| p.value).fold(0.0, f64::max);
    let mut label = format!("{}  {max:.2} {unit}", nsh_core::t!("panels.profiler_peak"));
    if limit.is_finite() {
        let slow_count = r
            .frames
            .iter()
            .filter(|f| point_in_window(f.start_ms, window) && f.duration_ms > limit)
            .count();
        label.push_str(&format!("   ·  > {limit} ms × {slow_count}"));
    }

    let drag = signal(None::<(f32, f32)>);
    let mut stack = view().w(px(width)).flex_shrink_0().flex_col().gap_1();

    if !r.timeline.is_empty() {
        let mut bars = view()
            .test_id("profile-timeline-canvas")
            .relative()
            .w(px(width))
            .h(px(100.))
            .bg(|| theme().muted)
            .overflow_hidden();
        if let Some(baseline) = super::compare_baseline() {
            let base_max = baseline
                .timeline
                .iter()
                .map(|p| p.value)
                .fold(f64::EPSILON, f64::max);
            for p in &baseline.timeline {
                if p.time_ms < 0. || p.time_ms > duration_ms {
                    continue;
                }
                let left = (p.time_ms / duration_ms) as f32 * width;
                let h = 96. * (p.value / base_max) as f32;
                bars = bars.child(
                    view()
                        .test_id("profile-baseline-bar")
                        .absolute()
                        .bottom(px(0.))
                        .left(px(left))
                        .w(px(2.))
                        .h(px(h.clamp(1., 96.)))
                        .bg(|| theme().muted_foreground.opacity(0.45)),
                );
            }
        }
        let bins = peaks(&r.timeline, width);
        let step = width / bins.len().max(1) as f32;
        let mut sample_offsets = Vec::with_capacity(bins.len());
        for (i, p) in bins {
            let tip = format!("{:.2} ms · {:.2} {unit}", p.time_ms, p.value);
            let height = 96. * (p.value / max.max(f64::EPSILON)) as f32;
            let in_window = point_in_window(p.time_ms, window);
            let bar = element_ref();
            let left = i as f32 * step;
            sample_offsets.push((bar, left));
            bars = bars.child(
                button()
                    .test_id(&format!("profile-sample-{i}"))
                    .element_ref(&bar)
                    .absolute()
                    .bottom(px(0.))
                    .left(px(left))
                    .w(px((step - 1.).clamp(1., 16.)))
                    .h(px(height.max(1.)))
                    .bg(move || {
                        let base = if p.value > limit {
                            theme().destructive
                        } else {
                            theme().ring
                        };
                        if in_window { base } else { base.opacity(0.28) }
                    })
                    .hover(|s| s.bg(|| theme().foreground))
                    .accessibility_label(SharedString::from(tip.clone()))
                    .tooltip(hint_tooltip(SharedString::from(tip.clone())))
                    .on_press(move || select(&tip)),
            );
        }
        // Render committed brush window or live drag preview.
        let overlay = view()
            .absolute()
            .inset_0()
            .pointer_events(PointerEvents::None)
            .child(dynamic(move || {
                let range = match drag.get() {
                    Some((a, b)) => Some((a.min(b) / width, (b - a).abs() / width)),
                    None => window.map(|(t0, t1)| {
                        (
                            (t0 / duration_ms).clamp(0., 1.) as f32,
                            ((t1 - t0) / duration_ms).clamp(0., 1.) as f32,
                        )
                    }),
                };
                let Some((left, w)) = range else {
                    return view().into_element();
                };
                view()
                    .absolute()
                    .top(px(0.))
                    .bottom(px(0.))
                    .left(relative(left))
                    .w(relative(w))
                    .bg(|| theme().primary.opacity(0.18))
                    .border_l_1()
                    .border_r_1()
                    .border_color(|| theme().primary)
                    .into_element()
            }));
        let bars = brush_interaction(
            bars.child(overlay),
            sample_offsets,
            drag,
            width,
            duration_ms,
        );
        stack = stack.child(with_context_menu(
            bars,
            profile_jump_menu(window.unwrap_or((0., duration_ms)), window),
        ));
    }

    stack = stack.child(time::ruler(width, duration_ms));

    let q = query.to_lowercase();
    let filtered_stages: Vec<&LaunchStage> = r
        .launch
        .iter()
        .filter(|stage| {
            (q.is_empty() || stage.name.to_lowercase().contains(&q))
                && overlaps_window(stage.start_ms, stage.duration_ms, window)
        })
        .collect();
    if !r.spans.is_empty() {
        stack = stack.child(lanes::threads(&r, width, high, window, &q));
    } else if !filtered_stages.is_empty() {
        let scale = width / duration_ms as f32;
        let mut lane_rows = view()
            .test_id("profile-launch-lanes")
            .w(px(width))
            .flex_col()
            .gap_1();
        for (index, stage) in filtered_stages.into_iter().enumerate() {
            let name = stage.name.clone();
            let timing = format!("{:.2} ms  +{:.2} ms", stage.start_ms, stage.duration_ms);
            let label = format!("{name} · {timing}");
            let x = scale * stage.start_ms as f32;
            let w = (scale * stage.duration_ms as f32).max(2.);
            let slow = stage.duration_ms > budget(high);
            let stage_window = (stage.start_ms, stage.start_ms + stage.duration_ms.max(1.));
            let stage_row = view()
                .w(px(width))
                .flex_col()
                .gap_0p5()
                .child(
                    text(format!("{name} · {timing}"))
                        .text_size(px(11.))
                        .w_full()
                        .truncate()
                        .text_color(|| theme().foreground),
                )
                .child(
                    view()
                        .relative()
                        .w(px(width))
                        .h(px(12.))
                        .bg(|| theme().muted)
                        .overflow_hidden()
                        .child(
                            button()
                                .test_id(&format!("profile-launch-{index}"))
                                .absolute()
                                .left(px(x))
                                .w(px(w))
                                .h(px(12.))
                                .bg(move || {
                                    if slow {
                                        theme().destructive
                                    } else {
                                        theme().ring
                                    }
                                })
                                .accessibility_label(SharedString::from(label.clone()))
                                .tooltip(hint_tooltip(SharedString::from(label.clone())))
                                .on_press(move || select(&label)),
                        ),
                );
            lane_rows = lane_rows.child(with_context_menu(
                stage_row,
                profile_jump_menu(stage_window, window),
            ));
        }
        stack = stack.child(lane_rows);
    }

    // All timeline bars, the shared time ruler, and every launch swimlane
    // share this single horizontal scroll container so timestamps stay aligned.
    let stack = time::track_hover(stack, width, duration_ms)
        .relative()
        .child(time::overlay(width, duration_ms, "profiler.hairline"));
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(caption(label))
        .on_wheel(move |e: &WheelEvent| {
            if e.modifiers.ctrl || e.modifiers.cmd {
                time::zoom_by_wheel(e.delta.points(px(32.)).y.0);
            }
        })
        .child(scroll().horizontal().w_full().child(stack))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[component]
    fn PlotHarness() -> impl IntoElement {
        use open_deveco_core::ProfileHotspot;
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::ZhCn);
        let r = ProfileReport {
            kind: Some(Kind::Cpu),
            duration_ms: 40,
            flame_roots: vec![0],
            flame_nodes: vec![
                FlameNode {
                    symbol: "renderPage".into(),
                    total_ms: 40.,
                    children: vec![1, 2],
                    ..Default::default()
                },
                FlameNode {
                    symbol: "renderText".into(),
                    parent: Some(0),
                    total_ms: 24.,
                    ..Default::default()
                },
                FlameNode {
                    symbol: "renderImage".into(),
                    parent: Some(0),
                    total_ms: 16.,
                    ..Default::default()
                },
            ],
            hotspots: vec![ProfileHotspot {
                symbol: "renderPage".into(),
                self_ms: 40.,
                total_ms: 40.,
                percent: 100.,
                ..Default::default()
            }],
            ..Default::default()
        };
        view()
            .w_full()
            .flex_col()
            .child(report(Arc::new(r), Kind::Cpu))
    }
    #[test]
    fn chart_controls_keep_the_same_report_when_switching_views() -> Result<(), String> {
        use nsh_engine::{EngineConfig, Points, Root, Size};
        let mut app = nsh_testing::Headless::start(EngineConfig {
            viewport: Size::new(Points(360.), Points(640.)),
            ..EngineConfig::new(Root::of::<PlotHarness>())
        })
        .expect("profiler plot");
        app.wait_for("renderPage")?;
        let plot = "id:profile-flame-canvas";
        assert_eq!(
            app.screen().layout(plot)?.unwrap().bounds.size.width,
            px(360.)
        );
        app.set_viewport(Size::new(px(850.), px(640.)))?;
        app.wait_for("renderPage")?;
        assert_eq!(
            app.screen().layout(plot)?.unwrap().bounds.size.width,
            px(850.)
        );
        app.press("+")?;
        app.wait_for("2×")?;
        assert_eq!(
            app.screen().layout(plot)?.unwrap().bounds.size.width,
            px(1700.)
        );
        app.press("调用树")?;
        app.wait_for("renderPage")?;
        app.press("自底向上")?;
        app.wait_for("▸ renderPage")?;
        app.press("▸ renderPage")?;
        app.wait_for("▾ renderPage")?;
        Ok(())
    }

    #[test]
    fn flame_keys_follow_visible_blocks_without_remounting() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PlotHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = nsh_testing::Headless::start(config).unwrap();
        let root = "id:profile-flame-0";
        app.wait_for(root)?;
        let original = app.screen().id(root)?;
        // Traverse the report controls and reach the first wide block.
        for _ in 0..12 {
            app.press_key("tab")?;
            if app.screen().selected(root)? {
                break;
            }
        }
        assert!(app.screen().selected(root)?);
        for (key, index) in [("up", 1), ("right", 2), ("left", 1), ("down", 0)] {
            app.press_key(key)?;
            assert!(
                app.screen()
                    .selected(&format!("id:profile-flame-{index}"))?,
                "{key}"
            );
            assert_eq!(app.screen().id(root)?, original);
        }
        // Enter opens the block reached with Tab, without zooming its subtree.
        app.press_key("tab")?;
        let expected = if app.screen().selected("id:profile-flame-2")? {
            "renderImage"
        } else {
            assert!(app.screen().selected("id:profile-flame-1")?);
            "renderText"
        };
        app.press_key("return")?;
        assert!(
            app.screen()
                .texts()
                .iter()
                .any(|text| text.starts_with(expected) && text.contains(" ms"))
        );
        assert!(!app.screen().matches("id:profiler.reset-zoom")?);
        assert_eq!(app.screen().id(root)?, original);
        app.press(root)?;
        app.wait_for("id:profiler.reset-zoom")?;
        app.press_key("up")?;
        assert!(app.screen().selected("id:profile-flame-1")?);
        app.press_key("escape")?;
        assert!(!app.screen().matches("id:profiler.reset-zoom")?);
        app.press_key("down")?;
        assert!(app.screen().selected(root)?);
        Ok(())
    }

    #[test]
    fn tree_search_shows_matches_without_changing_fold_state() -> Result<(), String> {
        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<PlotHarness>(),
        ))
        .unwrap();
        app.wait_for("调用树")?;
        app.press("调用树")?;
        let toggle = "id:profiler.fold-0";
        app.press(toggle)?;
        assert!(!app.screen().matches("renderText")?);
        app.type_text("id:profiler.search", "render")?;
        app.wait_for("renderText")?;
        assert!(!app.screen().matches(toggle)?);
        app.clear("id:profiler.search")?;
        app.wait_for(toggle)?;
        assert!(!app.screen().matches("renderText")?);
        app.press(toggle)?;
        app.wait_for("renderText")
    }

    #[component]
    fn TimelineHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let data = ProfileReport {
            duration_ms: 100,
            timeline: vec![
                ProfilePoint {
                    time_ms: 0.,
                    value: 10.,
                },
                ProfilePoint {
                    time_ms: 50.,
                    value: 20.,
                },
            ],
            launch: vec![LaunchStage {
                name: "Boot".into(),
                start_ms: 42.,
                duration_ms: 10.,
            }],
            ..Default::default()
        };
        view()
            .size_full()
            .flex_col()
            .child(report(Arc::new(data), Kind::Launch))
    }

    #[test]
    fn samples_are_clickable_under_the_brush_and_can_start_drags() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TimelineHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = nsh_testing::Headless::start(config).unwrap();
        let bar = "id:profile-sample-1";
        let clear = "id:profiler.clear-window";
        app.wait_for(bar)?;
        let sample_tip = "text:50.00 ms · 20.00 ms";
        assert!(!app.screen().matches(sample_tip)?);
        app.hover(bar)?;
        app.wait_for(sample_tip)?;
        app.press(bar)?;
        app.wait_for("id:profiler.selection")?;
        assert!(!app.screen().matches(clear)?);
        app.drag(bar, point(px(-120.), px(0.)), Default::default())?;
        app.wait_for(clear)?;
        // The second sample begins halfway through the timeline. Its local
        // x must not be mistaken for the start of the entire chart.
        app.wait_for("id:profile-launch-lanes")?;
        app.press("id:profile-sample-0")?;
        app.wait_for("text:0.00 ms · 10.00 ms")?;
        app.press(clear)?;
        assert!(!app.screen().matches(clear)?);
        app.drag(
            "id:profile-timeline-canvas",
            point(px(120.), px(0.)),
            Default::default(),
        )?;
        app.wait_for(clear)
    }

    #[component]
    fn NarrowFrame() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let report = ProfileReport {
            flame_roots: vec![0],
            flame_nodes: vec![
                FlameNode {
                    symbol: "outer".into(),
                    total_ms: 20.,
                    children: vec![1],
                    ..Default::default()
                },
                FlameNode {
                    symbol: "inner".into(),
                    total_ms: 1.,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let done = signal(false);
        view()
            .size_full()
            .flex_col()
            .child(flame(Arc::new(report), 240., "", None, element_ref()))
            .child(secondary_button("After", move || done.set(true)))
            .child(when(move || done.get(), || text("Reached")))
    }

    #[test]
    fn narrow_frames_are_named_but_skipped_during_tab_traversal() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<NarrowFrame>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:profile-flame-1")?;
        let bar = app
            .screen()
            .accessibility(Some("id:profile-flame-1"))?
            .unwrap();
        assert_eq!(bar.role, Some(AccessibilityRole::Button));
        assert!(bar.name.contains("inner"));
        // Canvas, wide frame, then the button after the chart.
        for _ in 0..3 {
            app.press_key("tab")?;
        }
        app.press_key("return")?;
        app.wait_for("Reached")
    }

    #[test]
    fn sibling_widths_preserve_parent_self_and_zoom() {
        let r = ProfileReport {
            flame_roots: vec![0],
            flame_nodes: vec![
                FlameNode {
                    total_ms: 10.,
                    self_ms: 2.,
                    children: vec![1, 2],
                    ..Default::default()
                },
                FlameNode {
                    total_ms: 6.,
                    ..Default::default()
                },
                FlameNode {
                    total_ms: 2.,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let b = layout(&r, 200.);
        assert_eq!(
            b[1],
            Block {
                index: 2,
                depth: 1,
                left: 120.,
                width: 40.
            }
        );
        assert_eq!(layout(&r, 400.)[1].width, 80.);
    }
    #[test]
    fn peaks_keep_single_frame_stalls_visible() {
        let mut points = vec![ProfilePoint::default(); 100];
        points[33].value = 32.;
        assert!(peaks(&points, 12.).iter().any(|(_, p)| p.value == 32.));
        assert_eq!(budget(true), 8.3);
        assert_eq!(budget(false), 16.6);
    }

    #[test]
    fn brush_window_filters_ranges_and_supports_flame_navigation() {
        assert_eq!(window_from_drag(50., 150., 200., 100.), Some((25., 75.)));
        assert_eq!(window_from_drag(150., 50., 200., 100.), Some((25., 75.)));
        assert_eq!(window_from_drag(10., 12., 200., 100.), None);
        assert!(overlaps_window(10., 20., Some((25., 40.))));
        assert!(!overlaps_window(0., 10., Some((25., 40.))));
        assert!(point_in_window(30., Some((25., 40.))));
        assert!(!point_in_window(50., Some((25., 40.))));

        let r = ProfileReport {
            flame_roots: vec![0],
            flame_nodes: vec![
                FlameNode {
                    symbol: "root".into(),
                    total_ms: 10.,
                    parent: None,
                    children: vec![1, 2],
                    ..Default::default()
                },
                FlameNode {
                    symbol: "left".into(),
                    total_ms: 6.,
                    parent: Some(0),
                    ..Default::default()
                },
                FlameNode {
                    symbol: "right".into(),
                    total_ms: 4.,
                    parent: Some(0),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let navigate = |i, key| next_flame_node(&r, Some(i), key, |_| true);
        assert_eq!(navigate(0, "up"), Some(1));
        assert_eq!(navigate(1, "right"), Some(2));
        assert_eq!(navigate(2, "left"), Some(1));
        assert_eq!(navigate(1, "down"), Some(0));
        assert_eq!(next_flame_node(&r, Some(0), "up", |i| *i != 1), Some(2));
        assert_eq!(next_flame_node(&r, Some(1), "down", |i| *i == 1), None);
        let zoomed = layout_from(&r, Some(1), 200.);
        assert_eq!(zoomed.len(), 1);
        assert_eq!(zoomed[0].index, 1);
        assert_eq!(zoomed[0].width, 200.);
    }

    #[component]
    fn CrossLaneHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let data = Arc::new(ProfileReport {
            kind: Some(Kind::Cpu),
            duration_ms: 1000,
            flame_roots: vec![0],
            flame_nodes: vec![
                FlameNode {
                    symbol: "App".into(),
                    module_name: "pages/Index.ets".into(),
                    total_ms: 1000.,
                    self_ms: 0.,
                    children: vec![1, 2],
                    ..Default::default()
                },
                FlameNode {
                    symbol: "renderList".into(),
                    module_name: "pages/Index.ets".into(),
                    line: Some(10),
                    total_ms: 600.,
                    self_ms: 600.,
                    parent: Some(0),
                    ..Default::default()
                },
                FlameNode {
                    symbol: "saveFile".into(),
                    module_name: "utils/io.ets".into(),
                    line: Some(20),
                    total_ms: 400.,
                    self_ms: 400.,
                    parent: Some(0),
                    ..Default::default()
                },
            ],
            timeline: (0..10)
                .map(|i| ProfilePoint {
                    time_ms: i as f64 * 100.,
                    value: if i == 5 { 30. } else { 8. },
                })
                .collect(),
            spans: vec![
                open_deveco_core::TraceSpan {
                    name: "renderList".into(),
                    start_ms: 420.,
                    duration_ms: 180.,
                    ..Default::default()
                },
                open_deveco_core::TraceSpan {
                    name: "saveFile".into(),
                    start_ms: 700.,
                    duration_ms: 120.,
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .test_id("set-window")
                    .on_press(|| time::set_range(Some((400., 650.))))
                    .child(text("Set window")),
            )
            .child(report(data, Kind::Cpu))
    }

    #[test]
    fn timeline_range_jump_filters_call_tree_and_opens_row_menu() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<CrossLaneHarness>());
        config.viewport = nsh_engine::Size::new(px(900.), px(720.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:profile-timeline-canvas")?;
        app.press("id:set-window")?;
        app.right_click("id:profile-timeline-canvas")?;
        app.wait_for("Jump To Profile And Select Trace Range")?;
        app.press("Jump To Profile And Select Trace Range")?;
        app.wait_for("renderList")?;
        app.wait_for("id:profiler.clear-window")?;
        assert!(!app.screen().matches("saveFile")?);
        app.right_click("id:profiler-tree-1")?;
        app.wait_for("Copy Call Stack")?;
        app.wait_for("Filter by Module")?;
        app.wait_for("Ask AI to Optimize")?;
        app.press("Copy Call Stack")?;
        let stack = app.screen().clipboard().unwrap_or_default();
        assert!(stack.contains("renderList"));
        assert!(stack.contains("App"));
        app.right_click("id:profiler-tree-1")?;
        app.wait_for("Focus in Flame Graph")?;
        app.press("Focus in Flame Graph")?;
        app.wait_for("id:profiler.reset-zoom")?;
        app.press("id:profiler.clear-window")?;
        app.right_click("id:profile-sample-5")?;
        app.wait_for("Query CallStack And Jump To Profile")?;
        app.press("Query CallStack And Jump To Profile")?;
        app.wait_for("id:profiler.clear-window")?;
        Ok(())
    }

    #[component]
    fn HeapBranchHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let heap = open_deveco_core::HeapSnapshotReport {
            fields: open_deveco_core::HeapEdges {
                offsets: vec![0, 2, 3, 4],
                objects: vec![1, 2, 3, 3],
            }
            .into(),
            references: open_deveco_core::HeapEdges {
                offsets: vec![0, 0, 1, 2, 4],
                objects: vec![0, 0, 1, 2],
            }
            .into(),
            objects: 4,
            dominators: vec![
                open_deveco_core::HeapDominator {
                    object_id: 1,
                    class_name: "Root".into(),
                    children: vec![3],
                    retained_bytes: 300,
                    ..Default::default()
                },
                open_deveco_core::HeapDominator {
                    object_id: 2,
                    class_name: "Left".into(),
                    retainer: Some(0),
                    dominator: Some(0),
                    distance: Some(1),
                    retained_bytes: 100,
                    ..Default::default()
                },
                open_deveco_core::HeapDominator {
                    object_id: 4,
                    class_name: "Right".into(),
                    retainer: Some(0),
                    dominator: Some(0),
                    distance: Some(1),
                    retained_bytes: 100,
                    ..Default::default()
                },
                open_deveco_core::HeapDominator {
                    object_id: 7,
                    class_name: "Target".into(),
                    retainer: Some(1),
                    dominator: Some(0),
                    distance: Some(2),
                    retained_bytes: 100,
                    ..Default::default()
                },
            ]
            .into(),
            classes: vec![
                open_deveco_core::HeapClass {
                    name: "Root".into(),
                    count: 1,
                    retained_bytes: 300,
                    ..Default::default()
                },
                open_deveco_core::HeapClass {
                    name: "Target".into(),
                    count: 1,
                    retained_bytes: 100,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let data = Arc::new(ProfileReport {
            kind: Some(Kind::Heap),
            heap: Some(heap),
            ..Default::default()
        });
        view()
            .size_full()
            .flex_col()
            .child(report(data, Kind::Heap))
    }

    #[test]
    fn branch_heap_shortest_paths_and_retainer_navigation() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<HeapBranchHarness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1400.), px(700.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("id:heap-class-1")?;
        app.press("id:heap-class-1")?;
        app.press("id:heap-object-3")?;
        app.press("id:heap_view.shortest_paths")?;
        app.wait_for("id:heap-path-0")?;
        app.wait_for("Shortest path 2/2")?;
        app.wait_for("Right @4")?;
        app.press("id:heap-path-1")?;
        app.press("id:heap-path-0")?;
        app.press("id:heap-back")?;
        app.press("id:heap-back")?;
        app.wait_for("Target @7")?;
        app.right_click("id:heap-object-3")?;
        app.wait_for("Copy Retainer Path")?;
        app.wait_for("Show in Dominator Tree")?;
        app.wait_for("Jump to Class Declaration")?;
        app.press("Copy Retainer Path")?;
        let path = app.screen().clipboard().unwrap_or_default();
        assert!(path.contains("Target @7"));
        assert!(path.contains("Root @1"));
        app.right_click("id:heap-object-3")?;
        app.press("Show in Dominator Tree")?;
        app.wait_for("id:heap-search")?;
        assert_eq!(app.screen().input_text("id:heap-search")?, Some("@7"));
        Ok(())
    }
}
