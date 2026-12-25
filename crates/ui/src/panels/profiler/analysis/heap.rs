//! Snapshot detail panes. The comparison reuses the current snapshot's arena,
//! so changing CompareTo keeps the selected object and its inspection path.
#[path = "heap/table.rs"]
mod table;
#[cfg(test)]
#[path = "heap/tests.rs"]
mod tests;

use super::super::{
    compare_with, heap_active_snapshot, heap_baseline, heap_baselines, heap_locked,
};
use crate::{
    controls::{
        button, context_menu_action, hint_tooltip, icon_button, icon_menu_radio_action_detail,
        item_background, lucide_icon, popup_menu, secondary_button, select_trigger, text_field,
        with_context_menu,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store,
};
use nsh_base::{resizable_panel, resizable_panel_group, theme};
use nsh_core::{geometry::Axis, prelude::*};
use open_deveco_core::{
    HeapDominator, HeapSnapshotReport as Heap, ProfileReport, WorkspaceSearchMatch,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
};

const PAGE: usize = 50;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Statistics,
    Comparison,
    Graph,
    Leaks,
}

impl Mode {
    fn compares(self) -> bool {
        matches!(self, Self::Comparison | Self::Leaks)
    }
}

#[derive(Default, Clone)]
struct Options {
    mode: Mode,
    query: String,
    case_sensitive: bool,
    expanded: HashSet<usize>,
    pages: usize,
    sort: table::Column,
    ascending: bool,
    include_weak: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Detail {
    #[default]
    Attributes,
    Fields,
    References,
    Dominators,
    Retainers,
}

#[derive(Clone, Default)]
struct Inspector {
    tab: Detail,
    index: Option<usize>,
    pages: usize,
    history: Vec<usize>,
    cursor: Option<usize>,
}

fn options() -> Signal<Options> {
    crate::projects::local()
}

fn inspector() -> Signal<Inspector> {
    crate::projects::local()
}

pub(super) fn reset() {
    options().set(Options::default());
    inspector().set(Inspector::default());
}

pub(super) fn focus_inspector_memory(node: &open_deveco_core::UiInspectorNode) {
    let widget = node.widget_type.trim();
    let query = if !widget.is_empty() {
        widget.to_owned()
    } else if node.pixel_map.is_some() {
        "PixelMap".to_owned()
    } else {
        String::new()
    };
    options().update(|s| {
        s.mode = if node.pixel_map.is_some() || node.memory_bytes.is_some() {
            Mode::Graph
        } else {
            Mode::Statistics
        };
        s.query = query;
        s.pages = 0;
        s.expanded.clear();
        s.sort = table::Column::Retained;
        s.ascending = false;
    });
    select(None);
}

fn select(index: Option<usize>) {
    inspector().update(|s| {
        if let Some(index) = index {
            if s.index != Some(index) {
                let position = s.cursor.map_or(0, |cursor| cursor + 1);
                s.history.truncate(position);
                s.history.push(index);
                s.cursor = Some(s.history.len() - 1);
            } else if s.cursor.is_none() {
                s.history = vec![index];
                s.cursor = Some(0);
            }
            s.index = Some(index);
        } else {
            s.index = None;
        }
        s.pages = 0;
    });
}

fn history_move(forward: bool) {
    inspector().update(|s| {
        let Some(cursor) = s.cursor else {
            return;
        };
        let next = if forward {
            (cursor + 1).min(s.history.len().saturating_sub(1))
        } else {
            cursor.saturating_sub(1)
        };
        if next != cursor {
            s.cursor = Some(next);
            s.index = s.history.get(next).copied();
            s.pages = 0;
        }
    });
}

fn history_select(position: usize) {
    inspector().update(|s| {
        if position < s.history.len() {
            s.cursor = Some(position);
            s.index = s.history.get(position).copied();
            s.pages = 0;
        }
    });
}

fn tab(
    key: &'static str,
    selected: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(key)
        .selected(selected)
        .px_1p5()
        .h(px(25.))
        .flex_shrink_0()
        .items_center()
        .border_b(px(2.))
        .border_color(move || {
            if selected() {
                theme().ring
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| s.bg(|| theme().accent))
        .on_press(on_press)
        .child(
            text(tr(key))
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
}

fn tabs() -> impl IntoElement {
    let mut row = view().flex_row().flex_shrink_0();
    for (key, mode) in [
        ("heap_view.statistics", Mode::Statistics),
        ("heap_view.comparison", Mode::Comparison),
        ("heap_view.graph", Mode::Graph),
        ("heap_view.leaks", Mode::Leaks),
    ] {
        row = row.child(tab(
            key,
            move || options().with(|s| s.mode == mode),
            move || {
                options().update(|s| {
                    if mode != s.mode {
                        s.mode = mode;
                        s.expanded.clear();
                        s.pages = 0;
                        s.sort = table::Column::Retained;
                        s.ascending = false;
                    }
                });
            },
        ));
    }
    scroll()
        .horizontal()
        .w_full()
        .h(px(27.))
        .flex_shrink_0()
        .child(row)
}

fn compare_to() -> impl IntoElement {
    let choices = heap_baselines();
    let mut row = view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1()
        .child(text(tr("heap_view.compare_to")).text_size(px(12.)));
    let mut container = view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_1()
        .px_1()
        .py_1();
    if choices.is_empty() {
        return container.child(
            row.child(
                text(tr("panels.profiler_heap_help"))
                    .flex_1()
                    .text_size(px(11.))
                    .text_color(|| theme().muted_foreground),
            ),
        );
    }
    let current = heap_baseline();
    let active = heap_active_snapshot();
    let selected = choices.iter().find(|c| Some(c.id) == current).cloned();
    let label = selected
        .as_ref()
        .map(|c| c.label.clone())
        .unwrap_or_else(|| tr_string("heap_view.select_baseline")());
    let mut trigger = select_trigger()
        .test_id("heap-baseline")
        .label(tr("heap_view.compare_to"))
        .flex_1()
        .min_w(px(140.))
        .max_w(px(300.))
        .h(px(25.))
        .disabled(heap_locked)
        .disabled_style(|s| s.opacity(0.45))
        .child(
            text(label)
                .truncate()
                .flex_1()
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
        .child(lucide_icon(Lucide::ChevronDown, 12., || {
            color(theme().muted_foreground)
        }));
    if let Some(selected) = &selected {
        let tip = selected.tooltip.clone();
        trigger = trigger.tooltip(hint_tooltip(tip));
    }
    let mut menu = popup_menu().trigger(trigger);
    for choice in choices {
        let id = choice.id;
        menu = menu.child(
            icon_menu_radio_action_detail(
                move || current == Some(id),
                choice.label,
                choice.detail,
                move || {
                    if Some(id) != current {
                        options().update(|s| {
                            s.expanded.clear();
                            s.pages = 0;
                        });
                        compare_with(id);
                    }
                },
            )
            .disabled(heap_locked),
        );
    }
    row = row.child(menu);
    container = container.child(row);
    if let (Some(active), Some(baseline)) = (active, selected) {
        let shallow_delta = active.shallow_bytes as i128 - baseline.shallow_bytes as i128;
        let objects_delta = active.objects as i128 - baseline.objects as i128;
        let pair = nsh_core::t!(
            "heap_view.compare_pair",
            current = active.label.as_str(),
            baseline = baseline.label.as_str()
        );
        let summary = format!(
            "{} · {} · {} {:+} B · {} {:+}",
            tr("profile_view.compare_summary")(),
            pair,
            tr("heap_view.shallow")(),
            shallow_delta,
            tr("heap_view.count")(),
            objects_delta,
        );
        let summary_tip = format!(
            "{}\n{}\n\n{}\n{}",
            nsh_core::t!("heap_view.active_snapshot", label = active.label.as_str()),
            active.detail,
            nsh_core::t!(
                "heap_view.baseline_snapshot",
                label = baseline.label.as_str()
            ),
            baseline.detail,
        );
        container = container.child(
            view()
                .w_full()
                .min_w(px(0.))
                .tooltip(hint_tooltip(summary_tip))
                .child(
                    text(summary)
                        .test_id("heap-compare-summary")
                        .w_full()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(|| theme().ring),
                ),
        );
    }
    container
}

fn search() -> impl IntoElement {
    let update = |v: &str| {
        options().update(|s| {
            s.query = v.to_owned();
            s.pages = 0;
        })
    };
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1()
        .px_1()
        .h(px(32.))
        .flex_shrink_0()
        .border_t_1()
        .border_color(|| theme().border)
        .child(lucide_icon(Lucide::Search, 14., || {
            color(theme().muted_foreground)
        }))
        .child(
            text_field()
                .test_id("heap-search")
                .flex_1()
                .min_w(px(0.))
                .max_w(px(320.))
                .h(px(25.))
                .placeholder(tr_string("heap_view.search"))
                .value(|| options().with(|s| s.query.clone()))
                .on_change(update),
        )
        .child(icon_button(
            Lucide::X,
            tr("heap_view.clear"),
            || false,
            move || update(""),
        ))
        .child(
            button()
                .test_id("heap-case")
                .h(px(24.))
                .px_1()
                .accessibility_label(tr("heap_view.case"))
                .selected(|| options().with(|s| s.case_sensitive))
                .bg(|| item_background(options().with(|s| s.case_sensitive), false))
                .hover(|s| s.bg(|| theme().accent))
                .on_press(|| {
                    options().update(|s| {
                        s.case_sensitive = !s.case_sensitive;
                        s.pages = 0;
                    })
                })
                .child(text("Cc").text_size(px(12.))),
        )
}

fn empty(key: &'static str) -> View {
    view()
        .flex_1()
        .w_full()
        .items_center()
        .justify_center()
        .p_2()
        .child(
            text(tr(key))
                .text_center()
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        )
}

fn object_label(n: &HeapDominator) -> String {
    format!("{} @{}", n.class_name, n.object_id)
}

fn attributes(n: &HeapDominator) -> View {
    let mut body = view().w_full().flex_col().p_2().gap_1().child(
        text(object_label(n))
            .text_size(px(12.))
            .text_color(|| theme().foreground),
    );
    for (key, value) in [
        (
            "heap_view.distance",
            n.distance
                .map_or_else(|| "—".to_string(), |d| d.to_string()),
        ),
        ("heap_view.shallow", format!("{} B", n.shallow_bytes)),
        ("heap_view.retained", format!("{} B", n.retained_bytes)),
        ("heap_view.native", format!("{} B", n.native_bytes)),
        (
            "heap_view.retained_native",
            format!("{} B", n.retained_native_bytes),
        ),
    ] {
        body = body.child(
            view()
                .w_full()
                .flex_row()
                .gap_2()
                .items_center()
                .child(
                    text(tr(key))
                        .flex_1()
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(text(value).text_size(px(12.))),
        );
    }
    body
}

fn link(n: &HeapDominator, i: usize, id: String, mark: &'static str) -> impl IntoElement {
    button()
        .test_id(&id)
        .w_full()
        .h(px(23.))
        .flex_row()
        .items_center()
        .gap_1()
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move || select(Some(i)))
        .child(text(mark).text_color(|| theme().muted_foreground))
        .child(text(object_label(n)).flex_1().truncate().text_size(px(12.)))
        .child(
            text(format!("{} B", n.retained_bytes))
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        )
}

fn edges(h: &Heap, index: usize, s: Inspector) -> View {
    let (graph, mark) = if s.tab == Detail::Fields {
        (&h.fields, "→")
    } else {
        (&h.references, "←")
    };
    let neighbours = graph.get(index);
    let mut body = view().w_full().flex_col().px_1().child(link(
        &h.dominators[index],
        index,
        "heap-inspected".into(),
        "●",
    ));
    if neighbours.is_empty() {
        return body.child(empty("heap_view.no_data"));
    }
    let limit = PAGE * (s.pages + 1);
    for (rank, &i) in neighbours.iter().take(limit).enumerate() {
        let i = i as usize;
        if let Some(n) = h.dominators.get(i) {
            body = body.child(link(n, i, format!("heap-edge-{rank}"), mark));
        }
    }
    if neighbours.len() > limit {
        body = body.child(secondary_button(tr("panels.profiler_more"), || {
            inspector().update(|s| s.pages += 1)
        }));
    }
    body
}

fn path(h: &Heap, index: usize, s: Inspector) -> View {
    let mut body = view().w_full().flex_col().px_1();
    let limit = PAGE * (s.pages + 1);
    let mut cursor = index;
    // Each path follows a single predecessor. Don't materialize long chains
    // when the inspector can only display the first page.
    for step in 0..h.dominators.len() {
        let Some(n) = h.dominators.get(cursor) else {
            break;
        };
        if step == limit {
            return body.child(secondary_button(tr("panels.profiler_more"), || {
                inspector().update(|s| s.pages += 1)
            }));
        }
        let i = cursor;
        body = body.child(link(
            n,
            i,
            format!("heap-path-{i}"),
            if step == 0 { "●" } else { "↑" },
        ));
        if i == 0 {
            return body;
        }
        let Some(next) = n.dominator else {
            break;
        };
        cursor = next;
    }
    empty("heap_view.disconnected")
}

fn shortest_paths(h: &Heap, start: usize, limit: usize) -> Vec<Vec<usize>> {
    if start >= h.dominators.len() {
        return Vec::new();
    }
    if start == 0 {
        return vec![vec![0]];
    }
    let mut distance = HashMap::new();
    let mut queue = VecDeque::new();
    distance.insert(start, 0usize);
    queue.push_back(start);
    while let Some(current) = queue.pop_front() {
        let current_distance = distance[&current];
        if current == 0 {
            continue;
        }
        for &parent in h.references.get(current) {
            let parent = parent as usize;
            if parent >= h.dominators.len() {
                continue;
            }
            if let std::collections::hash_map::Entry::Vacant(entry) = distance.entry(parent) {
                entry.insert(current_distance + 1);
                queue.push_back(parent);
            }
        }
    }
    let Some(&root_distance) = distance.get(&0) else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    let mut path = vec![start];
    fn walk(
        h: &Heap,
        current: usize,
        remaining: usize,
        distance: &HashMap<usize, usize>,
        path: &mut Vec<usize>,
        paths: &mut Vec<Vec<usize>>,
        limit: usize,
    ) {
        if paths.len() >= limit {
            return;
        }
        if current == 0 {
            paths.push(path.clone());
            return;
        }
        if remaining == 0 {
            return;
        }
        let Some(&current_distance) = distance.get(&current) else {
            return;
        };
        for &parent in h.references.get(current) {
            let parent = parent as usize;
            if distance.get(&parent) != Some(&(current_distance + 1)) {
                continue;
            }
            path.push(parent);
            walk(h, parent, remaining - 1, distance, path, paths, limit);
            path.pop();
            if paths.len() >= limit {
                return;
            }
        }
    }
    walk(
        h,
        start,
        root_distance,
        &distance,
        &mut path,
        &mut paths,
        limit,
    );
    paths
}

fn retainer_paths(h: &Heap, index: usize, s: Inspector) -> View {
    let limit = PAGE * (s.pages + 1);
    let paths = shortest_paths(h, index, 24);
    if paths.is_empty() {
        return empty("heap_view.disconnected");
    }
    let mut body = view().w_full().flex_col().px_1();
    for (path_index, path) in paths.iter().enumerate() {
        if path_index > 0 && paths.len() > 1 {
            body = body.child(
                text(format!(
                    "{} {}/{}",
                    tr("heap_view.shortest_path")(),
                    path_index + 1,
                    paths.len()
                ))
                .px_1()
                .py_0p5()
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
            );
        }
        for (step, &i) in path.iter().enumerate() {
            if step >= limit {
                return body.child(secondary_button(tr("panels.profiler_more"), || {
                    inspector().update(|s| s.pages += 1)
                }));
            }
            let Some(n) = h.dominators.get(i) else {
                continue;
            };
            let id = if path_index == 0 {
                format!("heap-path-{i}")
            } else {
                format!("heap-path-{path_index}-{i}")
            };
            body = body.child(link(n, i, id, if step == 0 { "●" } else { "↑" }));
        }
    }
    body
}

fn history_bar(r: Arc<ProfileReport>) -> impl IntoElement {
    dynamic(move || {
        let Some(h) = r.heap.as_ref() else {
            return view().into_element();
        };
        let s = inspector().get();
        let cursor = s.cursor;
        let back = cursor.is_some_and(|cursor| cursor > 0);
        let forward = cursor.is_some_and(|cursor| cursor + 1 < s.history.len());
        let mut bar = view()
            .w_full()
            .min_w(px(0.))
            .flex_row()
            .items_center()
            .gap_1()
            .px_1()
            .py_0p5()
            .flex_shrink_0();
        bar = bar
            .child(
                icon_button(
                    Lucide::ArrowLeft,
                    tr("heap_view.back"),
                    || false,
                    || history_move(false),
                )
                .test_id("heap-back")
                .disabled(move || !back),
            )
            .child(
                icon_button(
                    Lucide::ArrowRight,
                    tr("heap_view.forward"),
                    || false,
                    || history_move(true),
                )
                .test_id("heap-forward")
                .disabled(move || !forward),
            );
        for (position, &index) in s.history.iter().enumerate() {
            let Some(entry) = h.dominators.get(index) else {
                continue;
            };
            if position > 0 {
                bar = bar.child(
                    text("›")
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                );
            }
            let active = cursor == Some(position);
            bar = bar.child(
                button()
                    .test_id(&format!("heap-crumb-{position}"))
                    .selected(active)
                    .px_1()
                    .h(px(22.))
                    .max_w(px(150.))
                    .rounded(px(4.))
                    .hover(|st| st.bg(|| theme().accent))
                    .bg(move || item_background(active, false))
                    .on_press(move || history_select(position))
                    .child(
                        text(object_label(entry))
                            .truncate()
                            .text_size(px(11.))
                            .text_color(|| theme().foreground),
                    ),
            );
        }
        bar.into_element()
    })
}

fn jump_class_source(class: &str) -> bool {
    if class.trim().is_empty() {
        return false;
    }
    let root = store::current_project_root();
    let project = app_services().project;
    let Ok(matches) = project.search_workspace_text(&root, class, false, 64) else {
        return false;
    };
    let mut best: Option<(WorkspaceSearchMatch, usize)> = None;
    for found in matches.into_iter().filter(|m| {
        let path = m.relative_path.to_ascii_lowercase();
        path.ends_with(".ets") || path.ends_with(".ts") || path.ends_with(".etsx")
    }) {
        let preview = found.preview.to_lowercase();
        let needle = class.to_lowercase();
        let mut score = 0usize;
        if preview.contains(&format!("class {needle}"))
            || preview.contains(&format!("struct {needle}"))
            || preview.contains(&format!("interface {needle}"))
            || preview.contains(&format!("component struct {needle}"))
        {
            score += 100;
        }
        if preview.contains(&needle) {
            score += 20;
        }
        if best.as_ref().is_none_or(|(_, best)| score > *best) {
            best = Some((found, score));
        }
    }
    let Some((found, _)) = best else {
        return false;
    };
    let column = found.preview.find(class).map_or(found.column, |byte| {
        found.preview[..byte].encode_utf16().count() as u32 + 1
    });
    store::open_diagnostic_location(found.full_path, found.line, column);
    true
}

fn show_in_dominator_tree(index: usize, object_id: u64) {
    options().update(|s| {
        s.mode = Mode::Graph;
        s.query = format!("@{object_id}");
        s.pages = 0;
        s.expanded.clear();
    });
    select(Some(index));
}

fn heap_path_text(h: &Heap, index: usize) -> Option<String> {
    let paths = shortest_paths(h, index, 8);
    if paths.is_empty() {
        return None;
    }
    Some(
        paths
            .iter()
            .map(|path| {
                path.iter()
                    .filter_map(|&i| h.dominators.get(i).map(object_label))
                    .collect::<Vec<_>>()
                    .join(" ← ")
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn row_menu(h: &Heap, row: table::Row) -> Vec<AnyElement> {
    let (class, index) = match row {
        table::Row::Class(class_index) => {
            let name = h
                .classes
                .get(class_index)
                .map(|c| c.name.clone())
                .unwrap_or_default();
            let first = h
                .dominators
                .iter()
                .position(|node| node.class_name.as_ref() == name);
            (name, first)
        }
        table::Row::Object(index, _) => (
            h.dominators
                .get(index)
                .map(|node| node.class_name.to_string())
                .unwrap_or_default(),
            Some(index),
        ),
    };
    let source_class = class.clone();
    let source_available = !class.trim().is_empty();
    let path_text = index.and_then(|index| heap_path_text(h, index));
    let tree_target =
        index.and_then(|index| h.dominators.get(index).map(|node| (index, node.object_id)));
    vec![
        context_menu_action(
            Some(Lucide::FileCode),
            tr("heap_view.jump_class_source"),
            None,
            move || !source_available,
            move || {
                if !jump_class_source(&source_class) {
                    store::set_status_custom(tr("heap_view.source_missing")().to_string());
                }
            },
        )
        .into_element(),
        context_menu_action(
            Some(Lucide::Copy),
            tr("heap_view.copy_path"),
            None,
            {
                let available = path_text.is_some();
                move || !available
            },
            {
                let path_text = path_text.clone();
                move || {
                    if let Some(text) = &path_text {
                        store::copy_text_to_clipboard("Retainer Path", text.clone());
                    }
                }
            },
        )
        .into_element(),
        context_menu_action(
            Some(Lucide::GitGraph),
            tr("heap_view.show_in_dominators"),
            None,
            move || tree_target.is_none(),
            move || {
                if let Some((index, object_id)) = tree_target {
                    show_in_dominator_tree(index, object_id);
                }
            },
        )
        .into_element(),
    ]
}

fn details(r: Arc<ProfileReport>) -> View {
    let mut tabs = view().flex_row().flex_shrink_0();
    for (key, detail) in [
        ("heap_view.attributes", Detail::Attributes),
        ("heap_view.fields", Detail::Fields),
        ("heap_view.references", Detail::References),
        ("heap_view.dominator_paths", Detail::Dominators),
        ("heap_view.shortest_paths", Detail::Retainers),
    ] {
        tabs = tabs.child(tab(
            key,
            move || inspector().with(|s| s.tab == detail),
            move || {
                inspector().update(|s| {
                    s.tab = detail;
                    s.pages = 0;
                })
            },
        ));
    }
    let weak_toggle = button()
        .test_id("heap-weak")
        .selected(|| options().with(|s| !s.include_weak))
        .h(px(23.))
        .px_1p5()
        .rounded(px(4.))
        .hover(|st| st.bg(|| theme().accent))
        .on_press(|| {
            options().update(|s| s.include_weak = !s.include_weak);
        })
        .child(
            text(tr("heap_view.exclude_weak"))
                .text_size(px(11.))
                .text_color(|| theme().foreground),
        );
    view()
        .size_full()
        .flex_col()
        .child(history_bar(r.clone()))
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_shrink_0()
                .child(
                    scroll()
                        .horizontal()
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(27.))
                        .child(tabs),
                )
                .child(weak_toggle),
        )
        .child(dynamic(move || {
            let s = inspector().get();
            let h = r.heap.as_ref().unwrap();
            let Some(i) = s.index.filter(|&i| i < h.dominators.len()) else {
                return empty(if s.tab == Detail::Retainers {
                    "heap_view.choose_instance"
                } else {
                    "heap_view.no_data"
                })
                .into_element();
            };
            let content = match s.tab {
                Detail::Attributes => attributes(&h.dominators[i]),
                Detail::Fields | Detail::References => edges(h, i, s),
                Detail::Dominators => path(h, i, s),
                Detail::Retainers => retainer_paths(h, i, s),
            };
            scroll()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(content)
                .into_element()
        }))
}

pub(super) fn panel(r: Arc<ProfileReport>) -> impl IntoElement {
    let width = signal(900_f32);
    let height = signal(0_f32);
    let stacked = move || width.get() < 620.;
    let inspector = details(r.clone());
    let grid = view()
        .size_full()
        .flex_col()
        .child(when(
            || options().with(|s| s.mode.compares()),
            || dynamic(compare_to),
        ))
        .child(when(
            || options().with(|s| s.mode == Mode::Leaks),
            || {
                text(tr("heap_view.leaks_hint"))
                    .text_size(px(11.))
                    .px_1()
                    .text_color(|| theme().muted_foreground)
            },
        ))
        .child(when(
            || options().with(|s| s.mode == Mode::Graph),
            || {
                text(tr("panels.profiler_dominators"))
                    .text_size(px(12.))
                    .px_1()
            },
        ))
        .child(dynamic(move || {
            table::table(r.heap.as_ref().unwrap(), &options().get())
        }));
    view()
        .test_id("heap-panel")
        .w_full()
        .min_w(px(0.))
        .flex_1()
        .min_h(px(0.))
        .flex_col()
        .on_layout(move |b: &Bounds<Points>| width.set(b.size.width.0))
        .child(tabs())
        .child(
            view()
                .test_id("heap-grid")
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .on_layout(move |b: &Bounds<Points>| height.set(b.size.height.0))
                .child(
                    resizable_panel_group()
                        .axis(move || {
                            if stacked() {
                                Axis::Vertical
                            } else {
                                Axis::Horizontal
                            }
                        })
                        .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                        .child(
                            resizable_panel()
                                .size(move || {
                                    Some(if stacked() {
                                        px(height.get() * 0.54)
                                    } else {
                                        px(width.get() * 0.63)
                                    })
                                })
                                .min_size(move || {
                                    if stacked() {
                                        px((height.get() * 0.35).min(146.))
                                    } else {
                                        px(146.)
                                    }
                                })
                                .child(grid),
                        )
                        .child(
                            resizable_panel()
                                .min_size(move || {
                                    if stacked() {
                                        px((height.get() * 0.35).min(137.))
                                    } else {
                                        px(137.)
                                    }
                                })
                                .child(inspector),
                        ),
                ),
        )
        .child(search())
}
