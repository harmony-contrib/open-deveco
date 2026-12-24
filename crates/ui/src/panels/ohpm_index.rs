//! Docked OHPM Index: interactive dependency topology, reverse dependency
//! paths, package badges and inline README/Versions details.
use crate::store::ohpm_detail::ReadmeState;
use crate::{
    controls::{
        code, hint_tooltip, icon_button, lucide_icon, primary_button, scope_chip, secondary_button,
        text_field, tool_title,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
};
use nsh_base::theme;
use nsh_core::{LineHeight, element::ImageSrc, prelude::*};
use open_deveco_core::{
    OhpmAnalysis, OhpmDependencyNode as Node, OhpmPackageInfo as Package,
    OhpmVersionConflict as Conflict,
};
use std::{
    collections::{BTreeSet, HashSet},
    path::PathBuf,
    sync::Arc,
};

const CARD_W: f32 = 156.;
const CARD_H: f32 = 42.;
const COL_GAP: f32 = 34.;
const ROW_H: f32 = 54.;
const ZOOM_MIN: f32 = 0.6;
const ZOOM_MAX: f32 = 1.8;
const ZOOM_STEP: f32 = 0.15;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum DetailTab {
    #[default]
    Basic,
    Readme,
    Versions,
    Why,
}

#[derive(Clone)]
struct Selected {
    path: Vec<usize>,
    name: String,
    version: Option<String>,
    module: String,
    module_idx: usize,
}

#[derive(Clone)]
struct State {
    generation: u64,
    readme_generation: u64,
    loaded_root: Option<PathBuf>,
    busy: bool,
    data: Arc<OhpmAnalysis>,
    query: String,
    only_conflicts: bool,
    opened: HashSet<Vec<usize>>,
    closed: HashSet<Vec<usize>>,
    zoom: f32,
    selected: Option<Selected>,
    tab: DetailTab,
    readme: ReadmeState,
    readme_notice_dismissed: bool,
    show_conflicts: bool,
    pending: Option<(Conflict, String)>,
    error: String,
}

impl Default for State {
    fn default() -> Self {
        Self {
            generation: 0,
            readme_generation: 0,
            loaded_root: None,
            busy: false,
            data: Arc::default(),
            query: String::new(),
            only_conflicts: false,
            opened: HashSet::new(),
            closed: HashSet::new(),
            zoom: 1.,
            selected: None,
            tab: DetailTab::Basic,
            readme: ReadmeState::Unavailable,
            readme_notice_dismissed: false,
            show_conflicts: false,
            pending: None,
            error: String::new(),
        }
    }
}

fn state() -> Signal<State> {
    crate::projects::local::<State>()
}

#[derive(Clone, Copy, Default)]
struct FocusSelectedTab(bool);

fn focus_selected_tab() -> Signal<FocusSelectedTab> {
    crate::projects::local::<FocusSelectedTab>()
}
fn busy() -> bool {
    state().with(|s| s.busy) || crate::store::ohpm_busy() || crate::store::build_busy()
}

pub(crate) fn reset_workspace() {
    state().update(|s| {
        *s = State {
            generation: s.generation + 1,
            readme_generation: s.readme_generation.wrapping_add(1),
            ..Default::default()
        };
    });
}

fn refresh() {
    let project = app_services().project;
    let root = crate::store::current_project_root();
    state().update(|s| {
        s.generation += 1;
        s.readme_generation = s.readme_generation.wrapping_add(1);
        s.loaded_root = Some(root.clone());
        s.busy = true;
        s.error.clear();
        s.pending = None;
        s.opened.clear();
        s.closed.clear();
        s.selected = None;
        s.readme = ReadmeState::Unavailable;
        s.readme_notice_dismissed = false;
    });
    let generation = state().with_untracked(|s| s.generation);
    crate::plugins::background_task(
        move |_| project.analyze_ohpm(&root).map_err(|e| e.to_string()),
        move |result| {
            state().update(|s| {
                if s.generation != generation {
                    return;
                }
                s.busy = false;
                match result {
                    Ok(report) => {
                        s.data = Arc::new(report);
                        s.selected = None;
                    }
                    Err(error) => {
                        s.error = error;
                        s.data = Arc::default();
                    }
                }
            });
        },
    );
}

#[derive(Clone)]
struct ReadmeRequest {
    generation: u64,
    request: u64,
    name: String,
    version: Option<String>,
}

fn select_node(selected: Selected) {
    let mut fetch = None;
    state().update(|s| {
        let changed = s.selected.as_ref().is_none_or(|current| {
            current.name != selected.name || current.version != selected.version
        });
        s.tab = DetailTab::Basic;
        if !changed {
            s.selected = Some(selected);
            return;
        }
        let local_readme = package_meta(&s.data, &selected)
            .map(|meta| meta.readme.trim().to_owned())
            .filter(|readme| !readme.is_empty());
        s.readme_notice_dismissed = false;
        s.readme_generation = s.readme_generation.wrapping_add(1);
        s.readme = if let Some(content) = local_readme {
            ReadmeState::Ready {
                content,
                source_url: None,
            }
        } else if selected.path.len() == 1 {
            ReadmeState::Unavailable
        } else {
            fetch = Some(ReadmeRequest {
                generation: s.generation,
                request: s.readme_generation,
                name: selected.name.clone(),
                version: selected.version.clone(),
            });
            ReadmeState::Loading
        };
        s.selected = Some(selected);
    });
    if let Some(request) = fetch {
        fetch_readme(request);
    }
}

fn fetch_readme(request: ReadmeRequest) {
    let project = app_services().project;
    let root = crate::store::current_project_root();
    let source = crate::store::ohpm_registry();
    let language = crate::store::ohpm_detail::current_language();
    let name = request.name.clone();
    let version = request.version.clone();
    crate::plugins::background_task(
        move |_| {
            project
                .fetch_ohpm_package_readme(
                    &root,
                    source.as_deref(),
                    &name,
                    version.as_deref(),
                    language.as_deref(),
                )
                .map_err(|error| error.to_string())
        },
        move |result| {
            state().update(|s| {
                if s.generation != request.generation || s.readme_generation != request.request {
                    return;
                }
                let matches = s.selected.as_ref().is_some_and(|selected| {
                    selected.name == request.name && selected.version == request.version
                });
                if !matches {
                    return;
                }
                if let Some(next) = crate::store::ohpm_detail::readme_state_from_result(
                    &request.name,
                    request.version.as_deref(),
                    result,
                ) {
                    s.readme = next;
                }
            });
        },
    );
}

fn retry_readme() {
    let mut request = None;
    state().update(|s| {
        let target = s
            .selected
            .as_ref()
            .filter(|selected| selected.path.len() > 1)
            .map(|selected| (selected.name.clone(), selected.version.clone()));
        let Some((name, version)) = target else {
            return;
        };
        s.readme_generation = s.readme_generation.wrapping_add(1);
        s.readme = ReadmeState::Loading;
        s.readme_notice_dismissed = false;
        request = Some(ReadmeRequest {
            generation: s.generation,
            request: s.readme_generation,
            name,
            version,
        });
    });
    if let Some(request) = request {
        fetch_readme(request);
    }
}

fn dismiss_readme_notice() {
    state().update(|s| s.readme_notice_dismissed = true);
}

fn toggle_path(path: Vec<usize>, children: bool) {
    if !children {
        return;
    }
    state().update(|s| {
        let open = path_open(s, &path, false);
        if open {
            s.opened.remove(&path);
            s.closed.insert(path);
        } else {
            s.closed.remove(&path);
            s.opened.insert(path);
        }
    });
}

fn path_open(s: &State, path: &[usize], force: bool) -> bool {
    if force {
        return true;
    }
    if s.closed.contains(path) {
        return false;
    }
    if s.opened.contains(path) {
        return true;
    }
    path.len() <= 1
}

fn meta_for(data: &OhpmAnalysis, name: &str, version: Option<&str>) -> Option<Package> {
    if let Some(version) = version
        && let Some(item) = data.packages.get(&format!("{name}@{version}"))
    {
        return Some(item.clone());
    }
    data.packages
        .iter()
        .find(|(_, item)| item.name == name)
        .map(|(_, item)| item.clone())
}

fn package_meta<'a>(data: &'a OhpmAnalysis, selected: &Selected) -> Option<&'a Package> {
    if let Some(version) = &selected.version
        && let Some(item) = data.packages.get(&format!("{}@{version}", selected.name))
    {
        return Some(item);
    }
    data.packages
        .values()
        .find(|item| item.name == selected.name)
}

fn node_matches(node: &Node, conflicts: &HashSet<&str>, query: &str, only_conflicts: bool) -> bool {
    let conflict = conflicts.contains(node.name.as_str());
    let filtered = !only_conflicts || conflict;
    let text = query.is_empty()
        || node.name.to_lowercase().contains(query)
        || node.requested.to_lowercase().contains(query)
        || node
            .resolved
            .as_ref()
            .is_some_and(|v| v.to_lowercase().contains(query));
    (filtered && text)
        || node
            .children
            .iter()
            .any(|c| node_matches(c, conflicts, query, only_conflicts))
}

#[derive(Clone)]
struct LayoutNode {
    path: Vec<usize>,
    module_idx: usize,
    module: String,
    name: String,
    resolved: Option<String>,
    cycle: bool,
    conflict: bool,
    has_children: bool,
    open: bool,
    x: f32,
    y: f32,
}

struct Layout {
    nodes: Vec<LayoutNode>,
    edges: Vec<(usize, usize)>,
    width: f32,
    height: f32,
}

struct LayoutBuilder<'a> {
    state: &'a State,
    conflicts: &'a HashSet<&'a str>,
    query: &'a str,
    zoom: f32,
    rows: usize,
    max_depth: usize,
    nodes: Vec<LayoutNode>,
    edges: Vec<(usize, usize)>,
}

impl LayoutBuilder<'_> {
    fn append(
        &mut self,
        module_idx: usize,
        module: &str,
        parent: &[usize],
        items: &[Node],
        parent_node: Option<usize>,
    ) {
        for (index, node) in items.iter().enumerate() {
            if !node_matches(node, self.conflicts, self.query, self.state.only_conflicts) {
                continue;
            }
            let mut path = parent.to_vec();
            path.push(index);
            let depth = path.len();
            let forced = !self.query.is_empty();
            let open = !node.children.is_empty() && path_open(self.state, &path, forced);
            let id = self.nodes.len();
            self.nodes.push(LayoutNode {
                path: path.clone(),
                module_idx,
                module: module.to_owned(),
                name: node.name.clone(),
                resolved: node.resolved.clone(),
                cycle: node.cycle,
                conflict: self.conflicts.contains(node.name.as_str()),
                has_children: !node.children.is_empty(),
                open,
                x: 12. + (depth - 1) as f32 * (CARD_W + COL_GAP) * self.zoom,
                y: 12. + self.rows as f32 * ROW_H * self.zoom,
            });
            if let Some(parent_node) = parent_node {
                self.edges.push((parent_node, id));
            }
            self.rows += 1;
            self.max_depth = self.max_depth.max(depth);
            if open {
                self.append(module_idx, module, &path, &node.children, Some(id));
            }
        }
    }
}

fn layout(s: &State) -> Layout {
    let query = s.query.trim().to_lowercase();
    let conflicts: HashSet<&str> = s.data.conflicts.iter().map(|c| c.name.as_str()).collect();
    let zoom = s.zoom.clamp(ZOOM_MIN, ZOOM_MAX);
    let mut builder = LayoutBuilder {
        state: s,
        conflicts: &conflicts,
        query: &query,
        zoom,
        rows: 0,
        max_depth: 0,
        nodes: Vec::new(),
        edges: Vec::new(),
    };
    for (module_idx, module) in s.data.trees.iter().enumerate() {
        let matched = !s.only_conflicts
            || module
                .dependencies
                .iter()
                .any(|n| node_matches(n, &conflicts, &query, s.only_conflicts))
            || query.is_empty()
            || module.module.to_lowercase().contains(&query);
        if !matched {
            continue;
        }
        let depth = 1;
        let id = builder.nodes.len();
        let open = if !module.dependencies.is_empty() {
            path_open(s, &[module_idx], !query.is_empty())
        } else {
            false
        };
        builder.nodes.push(LayoutNode {
            path: vec![module_idx],
            module_idx,
            module: module.module.clone(),
            name: module.module.clone(),
            resolved: None,
            cycle: false,
            conflict: false,
            has_children: !module.dependencies.is_empty(),
            open,
            x: 12.,
            y: 12. + builder.rows as f32 * ROW_H * zoom,
        });
        builder.rows += 1;
        builder.max_depth = builder.max_depth.max(depth);
        if open {
            builder.append(
                module_idx,
                &module.module,
                &[module_idx],
                &module.dependencies,
                Some(id),
            );
        }
    }
    let columns = builder.max_depth.max(1) as f32;
    let width = ((columns - 1.) * (CARD_W + COL_GAP) + CARD_W) * zoom + 24.;
    let height = builder.rows.max(1) as f32 * ROW_H * zoom + 24.;
    Layout {
        nodes: builder.nodes,
        edges: builder.edges,
        width: width.max(240.),
        height,
    }
}
fn reverse_paths(data: &OhpmAnalysis, name: &str, version: Option<&str>) -> Vec<Vec<String>> {
    fn visit(
        nodes: &[Node],
        name: &str,
        version: Option<&str>,
        trail: &mut Vec<String>,
        out: &mut Vec<Vec<String>>,
    ) {
        if out.len() >= 24 {
            return;
        }
        for node in nodes {
            let label = match &node.resolved {
                Some(v) => format!("{}@{}", node.name, v),
                None => node.name.clone(),
            };
            trail.push(label);
            let matched = node.name == name
                && version.is_none_or(|expected| node.resolved.as_deref() == Some(expected));
            if matched {
                out.push(trail.clone());
            }
            if !node.cycle {
                visit(&node.children, name, version, trail, out);
            }
            trail.pop();
        }
    }
    let mut out = Vec::new();
    for tree in &data.trees {
        let mut trail = vec![tree.module.clone()];
        visit(&tree.dependencies, name, version, &mut trail, &mut out);
        if out.len() >= 24 {
            break;
        }
    }
    let mut seen = BTreeSet::new();
    out.retain(|path| seen.insert(path.join(" -> ")));
    out
}

fn conflict_card(c: &Conflict) -> View {
    let mut card = view()
        .w_full()
        .flex_col()
        .border_b_1()
        .border_color(|| theme().border)
        .gap_1()
        .p_2()
        .child(
            text(c.name.clone())
                .w_full()
                .min_w(px(0.))
                .truncate()
                .tooltip(hint_tooltip(c.name.clone()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.5))
                .text_color(|| theme().destructive),
        )
        .child(
            text(c.modules.join(", "))
                .w_full()
                .min_w(px(0.))
                .truncate()
                .tooltip(hint_tooltip(c.modules.join(", ")))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        );
    if let Some(v) = &c.current_override {
        let value = format!("overrides  ·  {v}");
        card = card.child(
            text(value.clone())
                .w_full()
                .min_w(px(0.))
                .truncate()
                .tooltip(hint_tooltip(value))
                .text_size(px(11.5)),
        );
    }
    card = card.child(
        text(tr(if c.can_override {
            "ohgraph.choose"
        } else {
            "ohgraph.local"
        }))
        .text_size(px(11.5)),
    );
    let mut choices = view().w_full().flex_row().flex_wrap().gap_1();
    for version in &c.versions {
        let version = version.clone();
        let cp = c.clone();
        let selected = (cp.name.clone(), version.clone());
        let editable = c.can_override;
        let label = version.clone();
        choices = choices.child(
            scope_chip(
                version.clone(),
                move || {
                    state().with(|s| {
                        s.pending
                            .as_ref()
                            .is_some_and(|(c, v)| c.name == selected.0 && *v == selected.1)
                    })
                },
                move || state().update(|s| s.pending = Some((cp.clone(), version.clone()))),
            )
            .min_w(px(0.))
            .max_w(relative(1.))
            .overflow_hidden()
            .tooltip(hint_tooltip(label))
            .disabled(move || !editable || busy()),
        );
    }
    card.child(choices)
}

fn conflicts_panel() -> View {
    let conflicts = state().with(|s| s.data.conflicts.clone());
    let mut list = view().w_full().flex_col();
    if conflicts.is_empty() {
        list = list.child(
            text(tr("ohgraph.none"))
                .text_size(px(12.))
                .p_2()
                .text_color(|| theme().muted_foreground),
        );
    }
    for c in &conflicts {
        list = list.child(conflict_card(c));
    }
    view()
        .w_full()
        .flex_col()
        .max_h(px(160.))
        .border_b_1()
        .border_color(|| theme().border)
        .child(scroll().w_full().flex_1().min_h(px(0.)).child(list))
        .child(when(
            || state().with(|s| s.pending.is_some()),
            || {
                view()
                    .w_full()
                    .flex_col()
                    .p_2()
                    .gap_1()
                    .bg(|| theme().muted)
                    .child(
                        text(|| {
                            state().with(|s| {
                                s.pending
                                    .as_ref()
                                    .map(|(c, v)| format!("{} -> {v}", c.name))
                                    .unwrap_or_default()
                            })
                        })
                        .w_full()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.)),
                    )
                    .child(text(tr("ohgraph.notice")).text_size(px(11.5)))
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                primary_button(tr("ohgraph.pin"), || {
                                    if let Some((conflict, version)) =
                                        state().with_untracked(|s| s.pending.clone())
                                    {
                                        crate::store::pin_ohpm_version(conflict, version);
                                        state().update(|s| s.pending = None);
                                    }
                                })
                                .disabled(busy),
                            )
                            .child(secondary_button(tr("ohgraph.cancel"), || {
                                state().update(|s| s.pending = None)
                            })),
                    )
            },
        ))
}

fn header() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_1p5()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_1()
                .child(
                    text_field()
                        .min_w(px(120.))
                        .flex_1()
                        .test_id("ohpm.search")
                        .placeholder(tr_string("ohgraph.filter"))
                        .value(|| state().with(|s| s.query.clone()))
                        .on_change(|text: &str| {
                            state().update(|s| {
                                if s.query != text {
                                    s.query = text.to_owned();
                                }
                            })
                        }),
                )
                .child(
                    scope_chip(
                        tr("ohgraph.only"),
                        || state().with(|s| s.only_conflicts),
                        || {
                            state().update(|s| {
                                s.only_conflicts = !s.only_conflicts;
                            })
                        },
                    )
                    .test_id("ohpm.only-conflicts"),
                )
                .child(
                    icon_button(Lucide::RefreshCw, tr("ohgraph.reload"), || false, refresh)
                        .disabled(busy)
                        .test_id("ohpm.reload"),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_1()
                .child(tool_title(Lucide::PackageSearch, tr("ohpm_index.graph")).flex_1())
                .child(
                    icon_button(
                        Lucide::ZoomOut,
                        tr("ohpm_index.zoom_out"),
                        || false,
                        || state().update(|s| s.zoom = (s.zoom - ZOOM_STEP).max(ZOOM_MIN)),
                    )
                    .test_id("ohpm.zoom.out"),
                )
                .child(
                    text(|| state().with(|s| format!("{}%", (s.zoom * 100.).round() as i32)))
                        .test_id("ohpm.zoom.label")
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    icon_button(
                        Lucide::ZoomIn,
                        tr("ohpm_index.zoom_in"),
                        || false,
                        || state().update(|s| s.zoom = (s.zoom + ZOOM_STEP).min(ZOOM_MAX)),
                    )
                    .test_id("ohpm.zoom.in"),
                )
                .child(
                    icon_button(
                        Lucide::RotateCcw,
                        tr("ohpm_index.zoom_reset"),
                        || false,
                        || state().update(|s| s.zoom = 1.),
                    )
                    .test_id("ohpm.zoom.reset"),
                )
                .child(
                    scope_chip(
                        || {
                            format!(
                                "{} ({})",
                                tr("ohgraph.conflicts")(),
                                state().with(|s| s.data.conflicts.len())
                            )
                        },
                        || state().with(|s| s.show_conflicts),
                        || state().update(|s| s.show_conflicts = !s.show_conflicts),
                    )
                    .test_id("ohpm.conflicts.toggle"),
                ),
        )
}

fn graph_canvas() -> AnyElement {
    let s = state().get();
    if s.busy {
        return text(tr("ohgraph.reading"))
            .text_size(px(13.))
            .p_3()
            .into_element();
    }
    if !s.error.is_empty() {
        return text(s.error.clone())
            .text_size(px(12.))
            .p_3()
            .text_color(|| theme().destructive)
            .into_element();
    }
    if s.data.trees.is_empty() {
        return text(tr("ohgraph.empty"))
            .text_size(px(12.))
            .p_3()
            .text_color(|| theme().muted_foreground)
            .into_element();
    }
    let layout = layout(&s);
    if layout.nodes.is_empty() {
        return text(tr("ohpm_index.no_match"))
            .text_size(px(12.))
            .p_3()
            .text_color(|| theme().muted_foreground)
            .into_element();
    }
    let zoom = s.zoom.clamp(ZOOM_MIN, ZOOM_MAX);
    let card_w = CARD_W * zoom;
    let card_h = CARD_H * zoom;
    let mut art = String::new();
    let stroke = color(theme().border).to_hex();
    if !layout.edges.is_empty() {
        art.push_str(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="0 0 {} {}">"#,
            layout.width, layout.height, layout.width, layout.height
        ));
        for &(from, to) in &layout.edges {
            let a = &layout.nodes[from];
            let b = &layout.nodes[to];
            let sx = a.x + card_w;
            let sy = a.y + card_h / 2.;
            let ex = b.x;
            let ey = b.y + card_h / 2.;
            let bend = ((ex - sx) * 0.5).max(8.);
            art.push_str(&format!(
                r#"<path d="M {sx:.1} {sy:.1} C {:.1} {sy:.1}, {:.1} {ey:.1}, {ex:.1} {ey:.1}" fill="none" stroke="{stroke}" stroke-width="1.4"/>"#,
                sx + bend,
                ex - bend
            ));
        }
        art.push_str("</svg>");
    }
    let mut canvas = view()
        .w(px(layout.width))
        .h(px(layout.height))
        .relative()
        .flex_shrink_0()
        .test_id("ohpm.canvas");
    if !art.is_empty() {
        canvas = canvas.child(
            svg(ImageSrc::svg_markup(&art))
                .absolute()
                .left(px(0.))
                .top(px(0.))
                .w(px(layout.width))
                .h(px(layout.height)),
        );
    }
    for node in layout.nodes {
        let path = node.path.clone();
        let children = node.has_children;
        let selected = state().with(|s| {
            s.selected
                .as_ref()
                .is_some_and(|selected| selected.path == path)
        });
        let key = path
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(".");
        let meta = meta_for(&s.data, &node.name, node.resolved.as_deref());
        let version = node
            .resolved
            .clone()
            .unwrap_or_else(|| nsh_core::t!("ohgraph.missing"));
        let is_root = node.path.len() == 1;
        let label = if is_root {
            node.name.clone()
        } else {
            format!("{}  {}", node.name, version)
        };
        let conflict = node.conflict;
        let has_children = node.has_children;
        let open = node.open;
        let cycle = node.cycle;
        let node_name = node.name.clone();
        let dependency_count = s
            .data
            .trees
            .get(node.module_idx)
            .map_or(0, |tree| tree.dependencies.len());
        let name_color = if conflict {
            theme().destructive
        } else {
            theme().foreground
        };
        let detail = Selected {
            path: path.clone(),
            name: node.name.clone(),
            version: node.resolved.clone(),
            module: node.module.clone(),
            module_idx: node.module_idx,
        };
        let badge_text = meta
            .as_ref()
            .map(|m| {
                if m.license.is_empty() {
                    "?".to_owned()
                } else {
                    m.license.clone()
                }
            })
            .unwrap_or_default();
        let has_badges = !badge_text.is_empty();
        let vulns = meta.as_ref().map_or(0, |m| m.vulnerabilities.len());
        let card = view()
            .absolute()
            .left(px(node.x))
            .top(px(node.y))
            .w(px(card_w))
            .h(px(card_h))
            .px_1p5()
            .rounded(px(6.))
            .border_1()
            .border_color(move || {
                if selected {
                    theme().ring
                } else if conflict {
                    theme().destructive
                } else {
                    theme().border
                }
            })
            .bg(move || {
                if selected {
                    theme().sidebar_primary
                } else {
                    theme().card
                }
            })
            .hover(|s| s.bg(|| theme().accent))
            .role(AccessibilityRole::Button)
            .focusable(true)
            .accessible(true)
            .label(SharedString::from(label.clone()))
            .test_id(&format!("ohpm.node.{key}"))
            .on_press(move |_: &PressEvent| {
                toggle_path(path.clone(), children);
                select_node(detail.clone());
            })
            .flex_col()
            .justify_center()
            .gap_0p5()
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(lucide_icon(
                        if has_children {
                            if open {
                                Lucide::ChevronDown
                            } else {
                                Lucide::ChevronRight
                            }
                        } else {
                            Lucide::Package
                        },
                        12.,
                        move || {
                            color(if conflict {
                                theme().destructive
                            } else {
                                theme().muted_foreground
                            })
                        },
                    ))
                    .child(
                        text(SharedString::from(node_name))
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px((11.5 * zoom.clamp(0.8, 1.25)).min(13.)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || name_color),
                    ),
            )
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .when(!is_root, |row| {
                        row.child(
                            text(SharedString::from(version.clone()))
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(10.5))
                                .text_color(|| theme().muted_foreground),
                        )
                    })
                    .when(is_root, |row| {
                        row.child(
                            text(SharedString::from(format!("{dependency_count} pkgs")))
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(10.5))
                                .text_color(|| theme().muted_foreground),
                        )
                    })
                    .when(has_badges, |row| {
                        row.child(
                            text(SharedString::from(badge_text.clone()))
                                .max_w(relative(0.5))
                                .truncate()
                                .text_size(px(9.5))
                                .text_color(|| theme().muted_foreground),
                        )
                    })
                    .when(vulns > 0, |row| {
                        row.child(lucide_icon(Lucide::TriangleExclamationPoint, 10., || {
                            color(theme().destructive)
                        }))
                    })
                    .when(cycle, |row| {
                        row.child(
                            text(tr("ohgraph.cycle"))
                                .text_size(px(9.))
                                .text_color(crate::theme::warning),
                        )
                    }),
            );
        canvas = canvas.child(card);
    }
    // Keep the topology inside a horizontal scroll region and vertical scroll.
    view()
        .w_full()
        .h_full()
        .min_h(px(0.))
        .child(
            scroll().horizontal().w_full().flex_1().min_h(px(0.)).child(
                scroll()
                    .w(px(layout.width.max(240.)))
                    .h_full()
                    .child(canvas),
            ),
        )
        .into_element()
}

fn detail_badges(meta: Option<&Package>) -> View {
    let mut badges = view().w_full().flex_row().flex_wrap().gap_1();
    let Some(meta) = meta else {
        return badges;
    };
    badges = badges.child(
        scope_chip(
            SharedString::from(if meta.installed {
                format!(
                    "{} {}",
                    tr("ohpm_index.size")(),
                    code::format_bytes(meta.size_bytes)
                )
            } else {
                nsh_core::t!("ohpm_index.not_installed")
            }),
            || true,
            || {},
        )
        .disabled(|| true),
    );
    badges = badges.child(
        scope_chip(
            SharedString::from(format!(
                "{} {}",
                tr("ohpm_index.license")(),
                if meta.license.is_empty() {
                    tr("ohpm_index.unknown")().to_string()
                } else {
                    meta.license.clone()
                }
            )),
            || true,
            || {},
        )
        .disabled(|| true),
    );
    let vulns = meta.vulnerabilities.len();
    badges = badges.child(
        scope_chip(
            if vulns == 0 {
                tr("ohpm_index.no_vuln")()
            } else {
                SharedString::from(nsh_core::t!("ohpm_index.vuln_count", count = vulns))
            },
            || true,
            || {},
        )
        .disabled(|| true),
    );
    badges
}

fn detail_info_row(label_key: &'static str, value: SharedString, id: &'static str) -> View {
    view()
        .test_id(id)
        .w_full()
        .flex_row()
        .items_start()
        .gap_2()
        .child(
            text(tr(label_key))
                .w(px(88.))
                .flex_shrink_0()
                .text_size(px(11.5))
                .text_color(move || theme().muted_foreground),
        )
        .child(
            text(value)
                .flex_1()
                .min_w(px(0.))
                .whitespace_normal()
                .text_size(px(12.))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().foreground),
        )
}

fn detail_readme_panel(s: &State) -> AnyElement {
    crate::ohpm_readme::readme_panel(
        "ohpm.readme",
        s.readme.clone(),
        s.readme_notice_dismissed,
        dismiss_readme_notice,
        Some(retry_readme),
    )
}

fn detail_basic_tab(s: &State, meta: Option<&Package>, selected: &Selected) -> AnyElement {
    let mut column = view().w_full().flex_col().gap_1p5();
    if let Some(meta) = meta
        && !meta.description.trim().is_empty()
    {
        column = column.child(
            text(SharedString::from(meta.description.trim().to_owned()))
                .test_id("ohpm.basic.description")
                .w_full()
                .whitespace_normal()
                .text_size(px(12.))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().foreground),
        );
    }
    column = column
        .child(
            text(tr("panels.ohpm_readme_title"))
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        )
        .child(detail_readme_panel(s));
    let version = selected
        .version
        .clone()
        .filter(|version| !version.trim().is_empty())
        .or_else(|| {
            meta.map(|meta| meta.version.clone())
                .filter(|version| !version.trim().is_empty())
        })
        .unwrap_or_else(|| nsh_core::t!("ohgraph.missing"));
    column = column.child(detail_info_row(
        "panels.ohpm_detail_version",
        SharedString::from(version),
        "ohpm.basic.version",
    ));
    if let Some(meta) = meta {
        let license = if meta.license.trim().is_empty() {
            nsh_core::t!("ohpm_index.unknown")
        } else {
            meta.license.trim().to_owned()
        };
        column = column.child(detail_info_row(
            "panels.ohpm_detail_license",
            SharedString::from(license),
            "ohpm.basic.license",
        ));
        let size = if meta.installed {
            code::format_bytes(meta.size_bytes)
        } else {
            nsh_core::t!("ohpm_index.not_installed")
        };
        column = column.child(detail_info_row(
            "ohpm_index.size",
            SharedString::from(size),
            "ohpm.basic.size",
        ));
        if !meta.homepage.trim().is_empty() {
            column = column.child(detail_info_row(
                "ohpm_index.homepage",
                SharedString::from(meta.homepage.trim().to_owned()),
                "ohpm.basic.homepage",
            ));
        }
    }
    scroll()
        .test_id("ohpm.basic")
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .child(column)
        .into_element()
}

fn detail_readme_tab(s: &State) -> AnyElement {
    scroll()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .child(view().w_full().p_1().child(detail_readme_panel(s)))
        .into_element()
}

fn detail_body() -> AnyElement {
    let s = state().get();
    let Some(selected) = s.selected.clone() else {
        return view()
            .w_full()
            .p_3()
            .child(
                text(tr("ohpm_index.select"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
            )
            .into_element();
    };
    let meta = package_meta(&s.data, &selected);
    let tabs = [
        (DetailTab::Basic, "ohpm_index.tab_basic", "ohpm.tab.basic"),
        (
            DetailTab::Readme,
            "ohpm_index.tab_readme",
            "ohpm.tab.readme",
        ),
        (
            DetailTab::Versions,
            "ohpm_index.tab_versions",
            "ohpm.tab.versions",
        ),
        (DetailTab::Why, "ohpm_index.tab_why", "ohpm.tab.why"),
    ];
    let mut strip = view().w_full().flex_row().flex_wrap().gap_1();
    let mut active_anchor = None;
    for (tab, key, id) in tabs {
        let anchor = element_ref();
        if s.tab == tab {
            active_anchor = Some(anchor);
        }
        strip = strip.child(
            view().key(format!("ohpm-detail-tab-{id}")).child(
                scope_chip(
                    tr(key),
                    move || s.tab == tab,
                    move || {
                        focus_selected_tab().set(FocusSelectedTab(true));
                        state().update(|s| s.tab = tab);
                    },
                )
                .element_ref(&anchor)
                .test_id(id),
            ),
        );
    }
    if focus_selected_tab().get_untracked().0
        && let Some(anchor) = active_anchor
    {
        crate::projects::after_render(move || {
            focus_selected_tab().set(FocusSelectedTab(false));
            anchor.focus();
        });
    }
    let name_label = selected.name.clone();
    let version_label = selected
        .version
        .clone()
        .unwrap_or_else(|| nsh_core::t!("ohgraph.missing"));
    let is_root = selected.path.len() == 1;
    let lockfile = s
        .data
        .trees
        .get(selected.module_idx)
        .map(|tree| tree.lockfile.clone());
    let content: AnyElement = if is_root {
        view()
            .w_full()
            .flex_col()
            .gap_1()
            .child(
                text(SharedString::from(format!(
                    "{} · {}",
                    tr("ohpm_index.module")(),
                    selected.module
                )))
                .text_size(px(12.)),
            )
            .child(match lockfile {
                Some(file) => secondary_button(tr("ohgraph.open"), move || {
                    crate::store::open_diagnostic_location(file.clone(), 1, 1)
                })
                .test_id("ohpm.open-lockfile")
                .into_element(),
                None => text(tr("ohgraph.empty")).text_size(px(12.)).into_element(),
            })
            .into_element()
    } else {
        match s.tab {
            DetailTab::Basic => detail_basic_tab(&s, meta, &selected),
            DetailTab::Readme => detail_readme_tab(&s),
            DetailTab::Versions => {
                let versions = meta
                    .as_ref()
                    .map(|m| m.versions.clone())
                    .unwrap_or_default();
                let mut list = view().w_full().flex_col().gap_1().test_id("ohpm.versions");
                if versions.is_empty() {
                    list = list.child(
                        text(tr("ohpm_index.no_versions"))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    );
                }
                for version in versions {
                    let current = selected.version.as_deref() == Some(version.as_str());
                    list = list.child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .px_1()
                            .py_0p5()
                            .rounded(px(4.))
                            .when(current, |v| v.bg(|| theme().muted))
                            .child(
                                text(SharedString::from(version))
                                    .text_size(px(12.))
                                    .font_weight(if current {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    }),
                            )
                            .when(current, |v| {
                                v.child(
                                    text(tr("ohpm_index.current"))
                                        .text_size(px(10.5))
                                        .text_color(crate::theme::success),
                                )
                            }),
                    );
                }
                let changelog = meta
                    .as_ref()
                    .map(|m| m.changelog.clone())
                    .unwrap_or_default();
                if !changelog.trim().is_empty() {
                    list = list.child(
                        view().w_full().pt_1().child(
                            nsh_base::text_view()
                                .test_id("ohpm.changelog")
                                .markdown(move || Some(SharedString::from(changelog.clone())))
                                .selectable(true),
                        ),
                    );
                }
                scroll()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .child(list)
                    .into_element()
            }
            DetailTab::Why => {
                let paths = reverse_paths(&s.data, &selected.name, selected.version.as_deref());
                let mut list = view().w_full().flex_col().gap_1().test_id("ohpm.why");
                if paths.is_empty() {
                    list = list.child(
                        text(tr("ohpm_index.why_none"))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    );
                }
                for (index, path) in paths.into_iter().enumerate() {
                    list = list.child(
                        view()
                            .w_full()
                            .test_id(&format!("ohpm.why.path.{index}"))
                            .flex_row()
                            .items_start()
                            .gap_1()
                            .child(lucide_icon(Lucide::GitBranch, 12., || {
                                color(theme().muted_foreground)
                            }))
                            .child(
                                text(SharedString::from(path.join(" → ")))
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(11.5))
                                    .whitespace_normal(),
                            ),
                    );
                }
                scroll()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .child(list)
                    .into_element()
            }
        }
    };
    view()
        .w_full()
        .h_full()
        .min_h(px(0.))
        .flex_col()
        .p_2()
        .gap_1p5()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    text(SharedString::from(name_label))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(13.)),
                )
                .when(!is_root, |row| {
                    row.child(
                        text(SharedString::from(version_label))
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    )
                }),
        )
        .when(!is_root, |v| v.child(detail_badges(meta)))
        .child(strip)
        .child(content)
        .into_element()
}

pub(crate) fn body() -> impl IntoElement {
    let target = computed(|| {
        (
            crate::store::current_project_root(),
            crate::store::ohpm_busy(),
        )
    });
    effect(move || {
        let (root, running) = target.get();
        let stale = state().with_untracked(|s| s.loaded_root.as_deref() != Some(root.as_path()));
        if !running && stale {
            untracked(refresh)
        }
    });
    view()
        .test_id("ohpm.index")
        .w_full()
        .min_w(px(0.))
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .p_2()
        .gap_1p5()
        .child(header())
        .child(dynamic(|| {
            if state().with(|s| s.show_conflicts) {
                vec![conflicts_panel().into_element()]
            } else {
                Vec::new()
            }
        }))
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .flex_col()
                .border_1()
                .border_color(|| theme().border)
                .rounded(px(6.))
                .overflow_hidden()
                .child(
                    view()
                        .w_full()
                        .flex_1()
                        .min_h(px(0.))
                        .child(dynamic(graph_canvas)),
                )
                .child(
                    view()
                        .w_full()
                        .h(px(320.))
                        .flex_shrink_0()
                        .border_t_1()
                        .border_color(|| theme().border)
                        .bg(|| theme().background)
                        .child(dynamic(detail_body)),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::set_app_services;
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreResult, LogRecordLevel, OhpmAdvisory, OhpmDependencyTree, OhpmPackageInfo,
        OhpmPackageReadme, OhpmVersionConflict, OutlineSymbol, ProjectInfo, ProjectService,
        ProjectTreeItem, RecentProjectRecord, ResourceEntry, ToolchainSettings,
    };

    static ANALYZE_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    type ReadmeGate = Arc<std::sync::Mutex<Option<(String, std::sync::mpsc::Receiver<()>)>>>;

    #[derive(Clone, Default)]
    struct Stub {
        readme_gate: ReadmeGate,
        readme_content:
            Arc<std::sync::Mutex<std::collections::HashMap<String, Result<String, String>>>>,
        readme_calls: Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl ProjectService for Stub {
        fn analyze_ohpm(&self, _root: &std::path::Path) -> CoreResult<OhpmAnalysis> {
            ANALYZE_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut packages = std::collections::BTreeMap::new();
            packages.insert(
                "pkg-b@2.1.0".into(),
                OhpmPackageInfo {
                    name: "pkg-b".into(),
                    version: "2.1.0".into(),
                    description: "Library B".into(),
                    license: "MIT".into(),
                    size_bytes: 2048,
                    readme: "# pkg-b\n\nUseful **library**.".into(),
                    changelog: "## 2.1.0\n\n- Added topology view".into(),
                    installed: true,
                    versions: vec!["2.1.0".into(), "1.0.0".into()],
                    vulnerabilities: vec![OhpmAdvisory {
                        id: "ADV-1".into(),
                        package: "pkg-b".into(),
                        range: "<3.0.0".into(),
                        severity: "high".into(),
                        summary: "Test advisory".into(),
                    }],
                    ..Default::default()
                },
            );
            let child = Node {
                name: "pkg-b".into(),
                requested: "^2".into(),
                resolved: Some("2.1.0".into()),
                cycle: false,
                children: vec![],
            };
            let root = Node {
                name: "pkg-a".into(),
                requested: "^1".into(),
                resolved: Some("1.0.0".into()),
                cycle: false,
                children: vec![child],
            };
            Ok(OhpmAnalysis {
                trees: vec![OhpmDependencyTree {
                    module: ".".into(),
                    lockfile: "/workspace/oh-package-lock.json5".into(),
                    dependencies: vec![root],
                }],
                conflicts: vec![OhpmVersionConflict {
                    name: "pkg-b".into(),
                    versions: vec!["2.1.0".into()],
                    modules: vec![".".into()],
                    current_override: None,
                    can_override: false,
                }],
                packages,
            })
        }
        fn list_ohpm_modules(
            &self,
            _root: &std::path::Path,
        ) -> CoreResult<Vec<open_deveco_core::OhpmModuleDeps>> {
            Ok(vec![])
        }
        fn name(&self) -> &'static str {
            "ohpm-index-stub"
        }
        fn detect_project(&self, root: &std::path::Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                arkui_x: None,
                name: "OhpmIndex".into(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
            Ok(())
        }
        fn list_project_files(&self, _: &std::path::Path) -> CoreResult<Vec<ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, _: &std::path::Path) -> CoreResult<String> {
            Ok(String::new())
        }
        fn write_project_file(&self, _: &std::path::Path, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn rename_project_file(&self, _: &std::path::Path, _: &std::path::Path) -> CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
            _: bool,
        ) -> CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &std::path::Path, _: &std::path::Path) -> CoreResult<()> {
            Ok(())
        }
        fn index_resources(&self, _: &std::path::Path) -> CoreResult<Vec<ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(&self, _: &std::path::Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }
        fn watch_workspace(&self, _: &std::path::Path) -> CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(&self, _: &std::path::Path, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn fetch_ohpm_package_readme(
            &self,
            _: &std::path::Path,
            _: Option<&str>,
            package_name: &str,
            version: Option<&str>,
            _: Option<&str>,
        ) -> CoreResult<OhpmPackageReadme> {
            let version = version.unwrap_or("1.0.0").to_owned();
            self.readme_calls
                .lock()
                .unwrap()
                .push(format!("{package_name}@{version}"));
            let gate = {
                let mut guard = self.readme_gate.lock().unwrap();
                if guard.as_ref().is_some_and(|(name, _)| name == package_name) {
                    guard.take().map(|(_, receiver)| receiver)
                } else {
                    None
                }
            };
            if let Some(receiver) = gate {
                let _ = receiver.recv_timeout(std::time::Duration::from_secs(5));
            }
            match self
                .readme_content
                .lock()
                .unwrap()
                .get(package_name)
                .cloned()
            {
                Some(Ok(content)) => Ok(OhpmPackageReadme {
                    name: package_name.to_owned(),
                    version,
                    content: Some(content),
                    source_url: Some("https://registry.example.test/readme.md".to_owned()),
                }),
                Some(Err(error)) => Err(open_deveco_core::CoreError::ProcessFailed(error)),
                None => Ok(OhpmPackageReadme {
                    name: package_name.to_owned(),
                    version,
                    content: None,
                    source_url: None,
                }),
            }
        }
    }

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        view().size_full().flex_col().child(body())
    }

    #[component]
    fn ReadmeHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        view().size_full().flex_col().child(dynamic(body))
    }

    #[test]
    fn topology_expands_zooms_and_shows_why_readme_versions_and_badges() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            project: Arc::new(Stub::default()),
            ..original
        });
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = nsh_engine::Size::new(px(520.), px(720.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:ohpm.node.0")?;
        app.wait_for("id:ohpm.node.0.0")?;
        // Clicking a collapsed package expands its dependency subgraph.
        app.press("id:ohpm.node.0.0")?;
        app.wait_for("id:ohpm.node.0.0.0")?;
        let zoom_label = |app: &Headless| -> Result<String, String> {
            Ok(app
                .screen()
                .texts()
                .iter()
                .find(|t| t.ends_with('%'))
                .unwrap_or(&"")
                .to_string())
        };
        let before = zoom_label(&app)?;
        app.press("id:ohpm.zoom.in")?;
        let after = zoom_label(&app)?;
        assert_ne!(before, after);
        app.press("id:ohpm.node.0.0.0")?;
        app.wait_for("text:/License MIT/")?;
        app.wait_for("1 vulnerability")?;
        // README details are rendered as Markdown text.
        app.wait_for("id:ohpm.readme")?;
        app.press("id:ohpm.tab.versions")?;
        app.wait_for("id:ohpm.versions")?;
        app.wait_for("text:/2.1.0/")?;
        app.press("id:ohpm.tab.why")?;
        app.wait_for("id:ohpm.why")?;
        app.wait_for("text:/pkg-b@2.1.0/")?;
        Ok(())
    }

    #[test]
    fn filtering_and_conflicts_toggle_keep_output_deterministic() {
        let conflicts = HashSet::from(["@test/pkg"]);
        let child = Node {
            name: "@test/pkg".into(),
            requested: "^2".into(),
            resolved: Some("2.1".into()),
            cycle: false,
            children: vec![],
        };
        let parent = Node {
            name: "entry".into(),
            requested: "1".into(),
            resolved: Some("1.0".into()),
            cycle: false,
            children: vec![child],
        };
        assert!(node_matches(&parent, &conflicts, "2.1", true));
        assert!(!node_matches(&parent, &conflicts, "zzz", true));
        assert_eq!(
            reverse_paths(&OhpmAnalysis::default(), "pkg-b", Some("2.1.0")).len(),
            0
        );
    }

    #[component]
    fn RemountHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        let shown = signal(true);
        view()
            .size_full()
            .flex_col()
            .child(primary_button("Toggle", move || {
                shown.set(!shown.get_untracked())
            }))
            .child(when(move || shown.get(), body))
    }

    #[test]
    fn basic_information_readme_loading_content_copy_notice_and_package_sync() -> Result<(), String>
    {
        let original = app_services();
        let _restore = Restore(original.clone());
        let stub = Stub::default();
        let (release, gate) = std::sync::mpsc::channel();
        stub.readme_gate
            .lock()
            .unwrap()
            .replace(("pkg-a".to_owned(), gate));
        stub.readme_content.lock().unwrap().insert(
            "pkg-a".to_owned(),
            Ok("# Registry README\n\n```ts\nconst remote = 1;\n```\n\n![Remote](https://cdn.other.test/logo.png)".to_owned()),
        );
        set_app_services(AppServices {
            project: Arc::new(stub.clone()),
            ..original
        });
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ReadmeHarness>());
        config.viewport = nsh_engine::Size::new(px(520.), px(720.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:ohpm.node.0.0")?;

        app.press("id:ohpm.node.0.0")?;
        app.wait_for("id:ohpm.readme.loading")?;
        app.wait_for("id:ohpm.basic.version")?;

        // Selecting another package replaces the pending request with local content.
        app.wait_for("id:ohpm.node.0.0.0")?;
        app.press("id:ohpm.node.0.0.0")?;
        app.wait_for("text:/Useful library/")?;
        release.send(()).unwrap();
        app.wait(std::time::Duration::from_millis(120))?;
        assert!(!app.screen().matches("Registry README")?);
        assert!(app.screen().matches("text:/Useful library/")?);

        // Returning to the first package loads the registry README.
        app.press("id:ohpm.node.0.0")?;
        app.wait_for("id:ohpm.readme")?;
        app.wait_for("Registry README")?;
        app.wait_for("id:ohpm.readme.notice")?;
        app.wait_for("id:ohpm.readme.image.restricted")?;

        app.press("label:Copy code >> nth=0")?;
        assert!(
            app.screen()
                .clipboard()
                .is_some_and(|text| text.contains("const remote = 1;")),
            "copy code should write the registry README block"
        );

        app.press("id:ohpm.readme.notice.dismiss")?;
        app.wait_for_gone("id:ohpm.readme.notice", std::time::Duration::from_secs(1))?;
        app.wait_for("id:ohpm.readme.image.restricted")?;

        app.press("id:ohpm.tab.versions")?;
        app.wait_for("id:ohpm.versions")?;
        app.press("id:ohpm.tab.basic")?;
        app.wait_for("Registry README")?;
        assert!(
            stub.readme_calls
                .lock()
                .unwrap()
                .iter()
                .any(|call| call == "pkg-a@1.0.0"),
            "registry README should be requested for the selected version"
        );
        Ok(())
    }

    #[test]
    fn basic_information_readme_shows_empty_unavailable_and_error_states() -> Result<(), String> {
        for (content, id, message) in [
            (
                Some(Ok("   \n".to_owned())),
                "id:ohpm.readme.empty",
                "The README is empty.",
            ),
            (
                None,
                "id:ohpm.readme.unavailable",
                "No README is provided for this package version.",
            ),
            (
                Some(Err("offline".to_owned())),
                "id:ohpm.readme.failed",
                "Could not load the README.",
            ),
        ] {
            let original = app_services();
            let _restore = Restore(original.clone());
            let stub = Stub::default();
            if let Some(result) = content {
                stub.readme_content
                    .lock()
                    .unwrap()
                    .insert("pkg-a".to_owned(), result);
            }
            set_app_services(AppServices {
                project: Arc::new(stub),
                ..original
            });
            let mut config =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ReadmeHarness>());
            config.viewport = nsh_engine::Size::new(px(520.), px(720.));
            config.environment.os = nsh_core::platform::Os::MacOs;
            config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            let mut app = Headless::start(config).unwrap();
            app.wait_for("id:ohpm.node.0.0")?;
            app.press("id:ohpm.node.0.0")?;
            app.wait_for(id)?;
            app.wait_for(message)?;
            app.press("id:ohpm.tab.readme")?;
            app.wait_for(id)?;
        }
        Ok(())
    }

    #[component]
    fn DetailKeyboardHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        state().update(|s| {
            s.data = Arc::default();
            s.loaded_root = Some(crate::store::current_project_root());
            s.readme = ReadmeState::Ready {
                content: "# pkg-b\n\nKeyboard README".into(),
                source_url: None,
            };
            s.selected = Some(Selected {
                path: vec![0, 0],
                name: "pkg-b".into(),
                version: Some("2.1.0".into()),
                module: ".".into(),
                module_idx: 0,
            });
            s.tab = DetailTab::Basic;
        });
        view().size_full().p_3().child(dynamic(detail_body))
    }

    #[test]
    fn detail_tabs_work_from_the_keyboard() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<DetailKeyboardHarness>());
        config.viewport = nsh_engine::Size::new(px(520.), px(420.));
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:ohpm.basic.version")?;
        app.wait_for("Keyboard README")?;

        app.press_key("tab")?;
        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for_gone("id:ohpm.basic.version", std::time::Duration::from_secs(1))?;
        app.wait_for("id:ohpm.readme")?;
        app.wait_for("Keyboard README")?;

        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("id:ohpm.versions")?;
        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("id:ohpm.why")?;
        Ok(())
    }

    #[test]
    fn filter_and_selection_survive_remount_without_duplicate_analysis() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        set_app_services(AppServices {
            project: Arc::new(Stub::default()),
            ..original
        });
        ANALYZE_CALLS.store(0, std::sync::atomic::Ordering::SeqCst);
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RemountHarness>());
        config.viewport = nsh_engine::Size::new(px(520.), px(720.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:ohpm.node.0")?;
        app.type_text("id:ohpm.search", "pkg-b")?;
        app.wait_for("id:ohpm.node.0.0")?;
        app.press("id:ohpm.node.0.0")?;
        app.press("id:ohpm.tab.versions")?;
        app.wait_for("id:ohpm.versions")?;
        assert_eq!(ANALYZE_CALLS.load(std::sync::atomic::Ordering::SeqCst), 1);
        app.press("Toggle")?;
        app.wait_for_gone("id:ohpm.search", std::time::Duration::from_secs(1))?;
        app.press("Toggle")?;
        app.wait_for("id:ohpm.search")?;
        assert_eq!(app.screen().input_text("id:ohpm.search")?, Some("pkg-b"));
        app.wait_for("id:ohpm.versions")?;
        assert_eq!(ANALYZE_CALLS.load(std::sync::atomic::Ordering::SeqCst), 1);
        Ok(())
    }
}
