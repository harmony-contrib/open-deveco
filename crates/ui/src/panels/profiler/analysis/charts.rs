//! NSH plot primitives and transient view state. The backend supplies all
//! sampling, timing, dominance and cost calculations.
use crate::{
    controls::{scope_chip, secondary_button, text_field},
    i18n::{tr, tr_string},
    store,
};
use nsh_base::{button, theme, tooltip};
use nsh_core::prelude::*;
use open_deveco_core::{
    FlameNode, HeapSnapshotReport, ProfilePoint, ProfileReport, ProfileSampleKind as Kind,
};
use std::{collections::HashSet, sync::Arc};

#[derive(Clone, Copy, Default, PartialEq)]
enum Mode {
    #[default]
    Plot,
    Tree,
    Callers,
}

#[derive(Default, Clone)]
struct Options {
    zoom: u8,
    high_rate: bool,
    query: String,
    expanded: HashSet<usize>,
    mode: Mode,
    pages: usize,
    selected: Option<String>,
}
fn options() -> Signal<Options> {
    crate::projects::local::<Options>()
}
pub(super) fn reset() {
    options().set(Options::default());
}
fn select(label: &str) {
    options().update(|s| s.selected = Some(label.into()));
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
                s.selected = None;
            })
        },
    )
}
fn scale() -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .child(
            secondary_button("−", || {
                options().update(|o| o.zoom = o.zoom.saturating_sub(1))
            })
            .disabled(|| options().with(|o| o.zoom == 0)),
        )
        .child(scope_chip(
            || -> SharedString { options().with(|o| format!("{}×", 1 << o.zoom).into()) },
            || false,
            || options().update(|o| o.zoom = 0),
        ))
        .child(
            secondary_button("+", || options().update(|o| o.zoom = (o.zoom + 1).min(6)))
                .disabled(|| options().with(|o| o.zoom == 6)),
        )
}

pub(super) fn report(r: Arc<ProfileReport>, kind: Kind) -> impl IntoElement {
    let cpu = matches!(kind, Kind::Cpu | Kind::NativeCpu);
    let heap = kind == Kind::Heap;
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
    } else if heap {
        controls = controls
            .child(mode("panels.profiler_classes", Mode::Plot))
            .child(mode("panels.profiler_dominators", Mode::Tree));
    } else if !r.frames.is_empty() {
        for high in [false, true] {
            controls = controls.child(scope_chip(
                if high { "120 Hz" } else { "60 Hz" },
                move || options().with(|s| s.high_rate == high),
                move || options().update(|s| s.high_rate = high),
            ));
        }
    }
    if !heap {
        controls = controls.child(when(
            move || !cpu || options().with(|s| s.mode == Mode::Plot),
            scale,
        ));
    }
    if cpu || heap || !r.launch.is_empty() {
        controls = controls.child(
            text_field()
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
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_1p5()
        .on_layout(move |bounds: &Bounds<Points>| viewport.set(bounds.size.width.0))
        .child(controls)
        .child(when(
            || options().with(|s| s.selected.is_some()),
            || {
                text(|| options().with(|s| s.selected.clone().unwrap_or_default()))
                    .text_size(px(11.))
                    .text_color(|| theme().ring)
                    .w_full()
            },
        ))
        .child(dynamic(move || {
            let s = options().get();
            let width = viewport.get().max(1.) * (1 << s.zoom) as f32;
            let mut out = view().w_full().flex_col().gap_1();
            let mut rows = Rows::new(&s);
            if let Some(h) = &r.heap {
                out = out.child(caption(format!(
                    "{} · {:.2} MiB",
                    h.objects,
                    h.shallow_bytes as f64 / 1048576.
                )));
                if h.compared && s.mode == Mode::Plot {
                    out = out.child(caption(nsh_core::t!("panels.profiler_diff")));
                }
                heap_rows(&mut rows, h);
            } else {
                out = out.child(caption(format!("{} ms", r.duration_ms)));
                if cpu {
                    match s.mode {
                        Mode::Plot => out = out.child(flame(r.clone(), width, &s.query)),
                        Mode::Tree => tree(&mut rows, r.clone()),
                        Mode::Callers => callers(&mut rows, r.clone()),
                    }
                } else {
                    if !r.timeline.is_empty() {
                        out = out.child(timeline(&r, kind, width, s.high_rate));
                    }
                    lanes(&mut rows, &r, width, s.high_rate);
                }
            }
            out.child(rows.finish()).into_element()
        }))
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
fn layout(r: &ProfileReport, width: f32) -> Vec<Block> {
    let total = cost(r);
    if total <= 0. {
        return Vec::new();
    }
    let mut stack = vec![];
    let mut x = 0.;
    for &root in &r.flame_roots {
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
fn flame(r: Arc<ProfileReport>, width: f32, query: &str) -> impl IntoElement {
    let blocks = layout(&r, width);
    let levels = 1 + blocks.iter().map(|n| n.depth).max().unwrap_or(0);
    let total = cost(&r);
    let mut canvas = view().test_id("profile-flame-canvas");
    let q = query.to_lowercase();
    for Block {
        index: i,
        depth,
        left,
        width: w,
    } in blocks
    {
        let n = &r.flame_nodes[i];
        let report = r.clone();
        let label = describe(n, total);
        let hue = if !q.is_empty() && n.symbol.to_lowercase().contains(&q) {
            0.42
        } else {
            0.02 + ((i + depth * 3) % 13) as f32 * 0.009
        };
        canvas = canvas.child(
            button()
                .absolute()
                .left(px(left))
                .top(px((levels - depth - 1) as f32 * 20.))
                .w(px((w - 0.6).max(1.)))
                .h(px(19.))
                .overflow_hidden()
                .bg(move || hsla(hue, 0.81, 0.68, 1.))
                .hover(|s| s.bg(hsla(0.55, 0.7, 0.72, 1.)))
                .tooltip(tooltip().child(text(label.clone())))
                .on_press(move || source(&report.flame_nodes[i], &label))
                .when(w > 18., |v| {
                    v.child(
                        text(n.symbol.clone())
                            .truncate()
                            .w_full()
                            .px_1()
                            .text_size(px(10.))
                            .text_color(hsla(0., 0., 0.12, 1.)),
                    )
                }),
        );
    }
    plot(width, levels as f32 * 20., canvas)
}

struct Rows<'a> {
    s: &'a Options,
    query: String,
    count: usize,
    view: View,
}
impl<'a> Rows<'a> {
    fn new(s: &'a Options) -> Self {
        Self {
            s,
            query: s.query.to_lowercase(),
            count: 0,
            view: view().w_full().flex_col().gap_1(),
        }
    }
    fn matches(&self, name: &str) -> bool {
        self.query.is_empty() || name.to_lowercase().contains(&self.query)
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
    fn row(
        &mut self,
        depth: usize,
        key: Option<usize>,
        title: String,
        info: String,
        open: impl Fn() + 'static,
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
                button().w(px(17.)).on_press(move || toggle(id)).child(
                    text(mark)
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                ),
            );
        }
        self.add(
            line.child(
                button()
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
            ),
        );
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
            rows.row(
                depth,
                (!n.children.is_empty()).then_some(i),
                n.symbol.clone(),
                metrics(n, total),
                move || source(&report.flame_nodes[i], &label),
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
        rows.row(
            0,
            None,
            format!("{marker} {}", h.symbol),
            format!(
                "{own} {:.2} ms · {all} {:.2} ms · {:.1}%",
                h.self_ms, h.total_ms, h.percent
            ),
            move || toggle(key),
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
                rows.row(
                    depth,
                    None,
                    title,
                    format!("{:.2} ms", site.self_ms),
                    move || source(&report.flame_nodes[j], &label),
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

fn heap_rows(rows: &mut Rows<'_>, h: &HeapSnapshotReport) {
    let shallow = nsh_core::t!("panels.profiler_shallow");
    let retained = nsh_core::t!("panels.profiler_retained");
    if rows.s.mode == Mode::Tree && !h.dominators.is_empty() {
        let mut stack = vec![(0, 0)];
        while let Some((i, depth)) = stack.pop() {
            let n = &h.dominators[i];
            if rows.matches(&n.class_name) {
                let title = format!("{} #{}", n.class_name, i);
                let info = format!(
                    "{shallow} {} B · {retained} {} B",
                    n.shallow_bytes, n.retained_bytes
                );
                let label = format!("{title}\n{info}");
                rows.row(
                    depth,
                    (!n.children.is_empty()).then_some(i),
                    title,
                    info,
                    move || select(&label),
                );
                if rows.more() {
                    break;
                }
            }
            if !rows.s.expanded.contains(&i) || !rows.query.is_empty() {
                stack.extend(n.children.iter().rev().map(|&c| (c, depth + 1)));
            }
        }
        return;
    }
    for c in &h.classes {
        if !rows.matches(&c.name) {
            continue;
        }
        let pct = 100. * c.shallow_bytes as f64 / h.shallow_bytes.max(1) as f64;
        let title = format!("{}  × {}  ·  {pct:.1}%", c.name, c.count);
        let mut info = format!(
            "{shallow} {} B · {retained} {} B",
            c.shallow_bytes, c.retained_bytes
        );
        if h.compared {
            info.push_str(&format!(
                "\nΔ {:+} · {:+} B · {:+} B",
                c.count_delta, c.shallow_delta, c.retained_delta
            ));
        }
        let label = format!("{title}\n{info}");
        rows.row(0, None, title, info, move || select(&label));
        if rows.more() {
            break;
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
fn timeline(r: &ProfileReport, kind: Kind, width: f32, high: bool) -> impl IntoElement {
    let unit = match kind {
        Kind::Memory => "PSS · MiB",
        Kind::Network => "KiB/s",
        _ => "ms",
    };
    let limit = if r.frames.is_empty() {
        f64::INFINITY
    } else {
        budget(high)
    };
    let max = r.timeline.iter().map(|p| p.value).fold(0.0, f64::max);
    let mut label = format!("{}  {max:.2} {unit}", nsh_core::t!("panels.profiler_peak"));
    if limit.is_finite() {
        label.push_str(&format!(
            "   ·  > {limit} ms × {}",
            r.frames.iter().filter(|f| f.duration_ms > limit).count()
        ));
    }
    let mut bars = view();
    let bins = peaks(&r.timeline, width);
    let step = width / bins.len().max(1) as f32;
    for (i, p) in bins {
        let tip = format!("{:.2} ms · {:.2} {unit}", p.time_ms, p.value);
        let height = 96. * (p.value / max.max(f64::EPSILON)) as f32;
        bars = bars.child(
            button()
                .absolute()
                .bottom(px(0.))
                .left(px(i as f32 * step))
                .w(px((step - 1.).clamp(1., 16.)))
                .h(px(height.max(1.)))
                .bg(move || {
                    if p.value > limit {
                        theme().destructive
                    } else {
                        theme().ring
                    }
                })
                .hover(|s| s.bg(|| theme().foreground))
                .tooltip(tooltip().child(text(tip.clone())))
                .on_press(move || select(&tip)),
        );
    }
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(caption(label))
        .child(plot(width, 100., bars))
}

fn lanes(rows: &mut Rows<'_>, r: &ProfileReport, width: f32, high: bool) {
    for stage in &r.launch {
        if !rows.matches(&stage.name) {
            continue;
        }
        let name = stage.name.clone();
        let timing = format!("{:.2} ms  +{:.2} ms", stage.start_ms, stage.duration_ms);
        let label = format!("{name} · {timing}");
        let scale = width / r.duration_ms.max(1) as f32;
        let x = scale * stage.start_ms as f32;
        let w = (scale * stage.duration_ms as f32).max(2.);
        let slow = stage.duration_ms > budget(high);
        rows.add(
            view()
                .w_full()
                .flex_col()
                .gap_1()
                .child(
                    text(format!("{name} · {timing}"))
                        .text_size(px(11.))
                        .w_full()
                        .truncate()
                        .text_color(|| theme().foreground),
                )
                .child(plot(
                    width,
                    12.,
                    view().child(
                        button()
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
                            .tooltip(tooltip().child(text(label.clone())))
                            .on_press(move || select(&label)),
                    ),
                )),
        );
        if rows.more() {
            break;
        }
    }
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
            flame_nodes: vec![FlameNode {
                symbol: "renderPage".into(),
                self_ms: 40.,
                total_ms: 40.,
                ..Default::default()
            }],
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
}
