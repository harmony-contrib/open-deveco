//! Live component data belongs to the viewport that produced the image.
use super::*;
use crate::panels::inspector::attributes::Filter;
use nsh_base::{resizable_panel, v_resizable};

pub(super) fn select(panel: Panel, index: usize) {
    panel.active.set(panel.index);
    panel.views[panel.index].selected.set(Some(index));
    let source = panel.views[panel.index]
        .components
        .with_untracked(|nodes| nodes.get(index).and_then(|node| node.debug_line.clone()));
    if let Some(source) = source {
        store::open_diagnostic_location(source.file.into(), source.line, source.column);
    }
}

pub(super) fn install(viewport: Viewport, nodes: Vec<UiInspectorNode>) {
    if viewport
        .components
        .with_untracked(|current| *current == nodes)
    {
        return;
    }
    let id = viewport.selected.get_untracked().and_then(|index| {
        viewport
            .components
            .with_untracked(|old| old.get(index).map(|node| node.id.clone()))
    });
    let selected = id
        .filter(|id| !id.is_empty())
        .and_then(|id| nodes.iter().position(|node| node.id == id));
    viewport.components.set(nodes);
    viewport.selected.set(selected);
}

fn header(label: &'static str) -> impl IntoElement {
    view()
        .h(px(24.))
        .flex_shrink_0()
        .w_full()
        .px_2()
        .flex_row()
        .items_center()
        .bg(|| theme().muted)
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            text(tr(label))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground)
                .text_size(px(11.5)),
        )
}

fn tree(panel: Panel) -> impl IntoElement {
    let viewport = panel.views[panel.index];
    let folded = signal(std::collections::HashSet::<usize>::new());
    let rows = computed(move || {
        let folded = folded.get();
        viewport.components.with(|nodes| {
            let mut skip = None;
            let mut rows = Vec::new();
            for (i, n) in nodes.iter().enumerate() {
                if skip.is_some_and(|depth| n.depth > depth) {
                    continue;
                }
                skip = folded.contains(&i).then_some(n.depth);
                let branch = nodes.get(i + 1).is_some_and(|child| child.depth > n.depth);
                rows.push((i, n.depth, branch, n.widget_type.clone(), n.id.clone()));
            }
            rows
        })
    });
    view()
        .test_id("preview.component-tree")
        .size_full()
        .flex_col()
        .min_h(px(0.))
        .child(header("inspector.tree"))
        .child(
            scroll()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .child(view().w_full().flex_col().child(each(
                    move || rows.get(),
                    |row| (row.0, row.1, row.2),
                    move |row, _| {
                        let (index, depth, branch, _, _) = row.get_untracked();
                        let active = move || viewport.selected.get() == Some(index);
                        let anchor = element_ref();
                        effect(move || {
                            if active() {
                                anchor.reveal(Default::default());
                            }
                        });
                        view()
                            .w_full()
                            .h(px(22.))
                            .flex_row()
                            .items_center()
                            .min_w(px(0.))
                            .pl(px((depth.min(12) * 10) as f32))
                            .style_when(active, |s| s.bg(|| theme().primary.opacity(0.16)))
                            .hover(|s| s.bg(|| theme().accent))
                            .child(
                                when(
                                    move || branch,
                                    move || {
                                        button()
                                            .w(px(16.))
                                            .h_full()
                                            .items_center()
                                            .justify_center()
                                            .expanded(move || {
                                                !folded.with(|items| items.contains(&index))
                                            })
                                            .on_press(move || {
                                                folded.update(|items| {
                                                    if !items.remove(&index) {
                                                        items.insert(index);
                                                    }
                                                })
                                            })
                                            .child(dynamic(move || {
                                                let closed =
                                                    folded.with(|items| items.contains(&index));
                                                lucide_icon(
                                                    if closed {
                                                        Lucide::ChevronRight
                                                    } else {
                                                        Lucide::ChevronDown
                                                    },
                                                    12.,
                                                    || color(theme().muted_foreground),
                                                )
                                                .into_element()
                                            }))
                                    },
                                )
                                .otherwise(|| view().w(px(16.))),
                            )
                            .child(
                                button()
                                    .test_id(&format!("preview.component-{index}"))
                                    .element_ref(&anchor)
                                    .selected(active)
                                    .flex_1()
                                    .h_full()
                                    .min_w(px(0.))
                                    .flex_row()
                                    .items_center()
                                    .on_press(move || select(panel, index))
                                    .child(
                                        text(move || {
                                            row.with(|(_, _, _, name, id)| format!("{name}  {id}"))
                                        })
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(|| theme().foreground),
                                    ),
                            )
                    },
                ))),
        )
}

pub(super) fn pane(panel: Panel) -> impl IntoElement {
    let viewport = panel.views[panel.index];
    let filter = Filter::new();
    let cursor = computed(|| {
        (
            store::active_file_snapshot().map(|(path, _)| path),
            store::editor_cursor_pos().0,
        )
    });
    effect(move || {
        let (path, line) = cursor.get();
        let Some(path) = path else {
            return;
        };
        let Some(region) = viewport
            .regions
            .with(|regions| find_region_for_cursor(regions, Some(&path), line).cloned())
        else {
            return;
        };
        let selected = viewport.selected.get_untracked();
        let index = viewport.components.with(|nodes| {
            let matches = |node: &UiInspectorNode| {
                node.debug_line.as_ref().is_some_and(|p| {
                    p.line == region.line
                        && p.column == region.column
                        && std::path::Path::new(&p.file) == path
                })
            };
            selected
                .filter(|i| nodes.get(*i).is_some_and(matches))
                .or_else(|| nodes.iter().position(matches))
        });
        if index.is_some() {
            viewport.selected.set(index);
        }
    });
    v_resizable()
        .size_full()
        .min_h(px(0.))
        .child(
            resizable_panel()
                .size(Some(px(124.)))
                .size_range(px(46.)..px(650.))
                .child(tree(panel)),
        )
        .child(
            resizable_panel().child(
                view()
                    .test_id("preview.attributes")
                    .size_full()
                    .min_h(px(0.))
                    .flex_col()
                    .child(header("inspector.attrs"))
                    .child(view().w_full().px_1().py_1().child(filter.input()))
                    .child(
                        scroll()
                            .w_full()
                            .flex_1()
                            .min_h(px(0.))
                            .child(dynamic(move || {
                                let index = viewport.selected.get().unwrap_or(0);
                                let mut list = view().w_full().min_w(px(0.)).flex_col().px_1();
                                if let Some(node) =
                                    viewport.components.with(|nodes| nodes.get(index).cloned())
                                {
                                    if node.rect.is_some() && !filter.searching() {
                                        list = list.child(filter.box_model(&node));
                                    }
                                    list = list.child(filter.groups(node.attributes));
                                }
                                list.into_element()
                            })),
                    ),
            ),
        )
}
