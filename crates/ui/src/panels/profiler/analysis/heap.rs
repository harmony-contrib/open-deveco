//! Snapshot detail panes. The comparison reuses the current snapshot's arena,
//! so changing CompareTo keeps the selected object and its inspection path.
#[path = "heap/table.rs"]
mod table;
#[cfg(test)]
#[path = "heap/tests.rs"]
mod tests;

use super::super::{compare_with, heap_baseline, heap_baselines};
use crate::{
    controls::{
        button, icon_button, icon_menu_check_action, item_background, lucide_icon, popup_menu,
        secondary_button, select_trigger, text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
};
use nsh_base::{resizable_panel, resizable_panel_group, theme};
use nsh_core::{geometry::Axis, prelude::*};
use open_deveco_core::{HeapDominator, HeapSnapshotReport as Heap, ProfileReport};
use std::{collections::HashSet, sync::Arc};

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

#[derive(Clone, Copy, Default)]
struct Inspector {
    tab: Detail,
    index: Option<usize>,
    pages: usize,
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

fn select(index: Option<usize>) {
    inspector().update(|s| {
        s.index = index;
        s.pages = 0;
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
    let current = heap_baseline();
    let label = choices
        .iter()
        .find(|(i, _)| Some(*i) == current)
        .map(|(_, name)| name.clone())
        .unwrap_or_default();
    let row = view()
        .flex_row()
        .items_center()
        .gap_1()
        .px_1()
        .py_1()
        .child(text(tr("heap_view.compare_to")).text_size(px(12.)));
    if choices.is_empty() {
        return row.child(
            text(tr("panels.profiler_heap_help"))
                .flex_1()
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        );
    }
    let mut menu = popup_menu().trigger(
        select_trigger()
            .test_id("heap-baseline")
            .label(tr("heap_view.compare_to"))
            .w(px(150.))
            .h(px(25.))
            .child(text(label).truncate().flex_1().text_size(px(12.)))
            .child(lucide_icon(Lucide::ChevronDown, 12., || {
                color(theme().muted_foreground)
            })),
    );
    for (i, name) in choices {
        menu = menu.child(icon_menu_check_action(
            move || current == Some(i),
            name,
            move || {
                if Some(i) != current {
                    options().update(|s| {
                        s.expanded.clear();
                        s.pages = 0;
                    });
                    compare_with(i);
                }
            },
        ));
    }
    row.child(menu)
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
        let parent = if s.tab == Detail::Retainers {
            n.retainer
        } else {
            n.dominator
        };
        let Some(next) = parent else {
            break;
        };
        cursor = next;
    }
    empty("heap_view.disconnected")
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
    view()
        .size_full()
        .flex_col()
        .child(
            scroll()
                .horizontal()
                .w_full()
                .h(px(27.))
                .flex_shrink_0()
                .child(tabs),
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
                Detail::Dominators | Detail::Retainers => path(h, i, s),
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
        .child(when(|| options().with(|s| s.mode.compares()), compare_to))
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
