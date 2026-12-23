//! The graph can contain millions of objects. Limit row construction before
//! expanding constructors, and never scan the heap once per expanded class.
use super::*;
use open_deveco_core::HeapClass;
use std::collections::HashMap;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Column {
    Constructor,
    Count,
    Distance,
    Shallow,
    #[default]
    Retained,
    Native,
    RetainedNative,
}

const STATS: &[Column] = &[
    Column::Constructor,
    Column::Count,
    Column::Distance,
    Column::Shallow,
    Column::Retained,
    Column::Native,
    Column::RetainedNative,
];

const DELTAS: &[Column] = &[
    Column::Constructor,
    Column::Count,
    Column::Shallow,
    Column::Retained,
];

impl Column {
    fn width(self) -> f32 {
        match self {
            Self::Constructor => 188.,
            Self::Distance => 80.,
            Self::Count => 92.,
            Self::RetainedNative => 147.,
            _ => 128.,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Constructor => "panels.profiler_classes",
            Self::Count => "heap_view.count",
            Self::Distance => "heap_view.distance",
            Self::Shallow => "heap_view.shallow",
            Self::Retained => "heap_view.retained",
            Self::Native => "heap_view.native",
            Self::RetainedNative => "heap_view.retained_native",
        }
    }

    fn order(self, a: &HeapClass, b: &HeapClass, compare: bool) -> std::cmp::Ordering {
        match self {
            Self::Constructor => a.name.cmp(&b.name),
            Self::Count if compare => a.count_delta.cmp(&b.count_delta),
            Self::Count => a.count.cmp(&b.count),
            Self::Distance => a.distance.cmp(&b.distance),
            Self::Shallow if compare => a.shallow_delta.cmp(&b.shallow_delta),
            Self::Shallow => a.shallow_bytes.cmp(&b.shallow_bytes),
            Self::Retained if compare => a.retained_delta.cmp(&b.retained_delta),
            Self::Retained => a.retained_bytes.cmp(&b.retained_bytes),
            Self::Native => a.native_bytes.cmp(&b.native_bytes),
            Self::RetainedNative => a.retained_native_bytes.cmp(&b.retained_native_bytes),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Row {
    Class(usize),
    Object(usize, usize),
}

fn visible(h: &Heap, s: &Options, limit: usize) -> Vec<Row> {
    let mut rows = Vec::new();
    let query = s.query.trim();
    if let Some(id) = query.strip_prefix('@') {
        if let Ok(id) = id.parse::<u64>()
            && let Some(i) = h.dominators.iter().position(|n| n.object_id == id)
        {
            rows.push(Row::Object(i, 0));
        }
        return rows;
    }
    let query = if s.case_sensitive {
        query.to_owned()
    } else {
        query.to_lowercase()
    };
    let matches = |name: &str| {
        query.is_empty()
            || if s.case_sensitive {
                name.contains(&query)
            } else {
                name.to_lowercase().contains(&query)
            }
    };
    if s.mode == Mode::Graph {
        if !query.is_empty() {
            return h
                .dominators
                .iter()
                .enumerate()
                .filter(|(_, n)| matches(&n.class_name))
                .take(limit)
                .map(|(i, _)| Row::Object(i, 0))
                .collect();
        }
        let mut stack = vec![(0, 0)];
        while let Some((i, depth)) = stack.pop() {
            let Some(n) = h.dominators.get(i) else {
                continue;
            };
            rows.push(Row::Object(i, depth));
            if rows.len() >= limit {
                break;
            }
            if !s.expanded.contains(&i) {
                stack.extend(
                    n.children
                        .iter()
                        .take(limit - rows.len())
                        .rev()
                        .map(|&j| (j, depth + 1)),
                );
                // Older pending siblings past the page cannot become visible.
                if stack.len() > limit {
                    stack.drain(..stack.len() - limit);
                }
            }
        }
        return rows;
    }
    let compare = s.mode.compares();
    let mut classes: Vec<_> = h
        .classes
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            if !matches(&c.name)
                || (!compare && c.count == 0)
                || (s.mode == Mode::Leaks && c.retained_delta <= 0)
                || (c.shallow_bytes == 0 && c.name == "(GC roots)")
                || (c.count == 1
                    && c.shallow_bytes == 0
                    && h.dominators
                        .first()
                        .is_some_and(|root| root.class_name.as_ref() == c.name))
            {
                return None;
            }
            Some(i)
        })
        .collect();
    let order = |&i: &usize, &j: &usize| {
        let (a, b) = (&h.classes[i], &h.classes[j]);
        let ord = s.sort.order(a, b, compare);
        let ord = if s.ascending { ord } else { ord.reverse() };
        ord.then_with(|| a.name.cmp(&b.name))
    };
    if classes.len() > limit {
        classes.select_nth_unstable_by(limit, order);
        classes.truncate(limit);
    }
    classes.sort_unstable_by(order);
    let mut expanded: HashMap<_, Vec<usize>> = classes
        .iter()
        .filter(|&i| s.expanded.contains(i))
        .map(|&i| (h.classes[i].name.as_str(), Vec::new()))
        .collect();
    if !expanded.is_empty() {
        for (i, node) in h.dominators.iter().enumerate() {
            if let Some(group) = expanded.get_mut(node.class_name.as_ref())
                && group.len() < limit
            {
                group.push(i);
            }
        }
    }
    for i in classes {
        rows.push(Row::Class(i));
        if let Some(group) = expanded.get(h.classes[i].name.as_str()) {
            rows.extend(
                group
                    .iter()
                    .take(limit - rows.len())
                    .map(|&j| Row::Object(j, 1)),
            );
        }
        if rows.len() >= limit {
            break;
        }
    }
    rows
}

fn header(columns: &[Column], s: &Options) -> View {
    let mut header = view()
        .w_full()
        .flex_row()
        .h(px(24.))
        .flex_shrink_0()
        .bg(|| theme().muted);
    for &col in columns {
        let prefix = if s.mode.compares() && col != Column::Constructor {
            "Δ "
        } else {
            ""
        };
        let order = if col != s.sort || s.mode == Mode::Graph {
            ""
        } else if s.ascending {
            " ↑"
        } else {
            " ↓"
        };
        let label = text(format!("{prefix}{}{order}", tr(col.key())()))
            .text_size(px(11.))
            .truncate();
        if s.mode == Mode::Graph {
            header = header.child(label.w(px(col.width())).px_1());
        } else {
            header = header.child(
                button()
                    .test_id(&format!("heap-sort-{}", col.key()))
                    .w(px(col.width()))
                    .h_full()
                    .px_1()
                    .items_center()
                    .hover(|s| s.bg(|| theme().accent))
                    .on_press(move || {
                        options().update(|s| {
                            s.ascending = if s.sort == col {
                                !s.ascending
                            } else {
                                matches!(col, Column::Constructor | Column::Distance)
                            };
                            s.sort = col;
                            s.pages = 0;
                        })
                    })
                    .child(label),
            );
        }
    }
    header
}

fn percent(value: u64, total: u64) -> String {
    if total == 0 {
        String::new()
    } else {
        format!("{:.1}%", value as f64 * 100. / total as f64)
    }
}

fn size(n: u64, total: u64) -> (String, String) {
    (format!("{:.2} KB", n as f64 / 1024.), percent(n, total))
}

fn cell(column: Column, value: String, share: String) -> View {
    let mut body = view()
        .flex_row()
        .w(px(column.width()))
        .px_1()
        .gap_1()
        .items_center()
        .child(text(value).truncate().text_size(px(11.)));
    if !share.is_empty() {
        body = body.child(
            text(share)
                .truncate()
                .text_size(px(10.))
                .text_color(|| theme().muted_foreground),
        );
    }
    body
}

fn line(row: Row, h: &Heap, s: &Options) -> AnyElement {
    let compare = s.mode.compares();
    let (id, title, depth, object, expand, metrics) = match row {
        Row::Class(i) => {
            let c = &h.classes[i];
            let cells = if compare {
                vec![
                    cell(Column::Count, format!("{:+}", c.count_delta), String::new()),
                    cell(
                        Column::Shallow,
                        format!("{:+} B", c.shallow_delta),
                        String::new(),
                    ),
                    cell(
                        Column::Retained,
                        format!("{:+} B", c.retained_delta),
                        String::new(),
                    ),
                ]
            } else {
                stats(
                    h,
                    Some(c.count),
                    c.distance,
                    c.shallow_bytes,
                    c.retained_bytes,
                    c.native_bytes,
                    c.retained_native_bytes,
                )
            };
            (
                format!("heap-class-{i}"),
                c.name.clone(),
                0,
                None,
                (c.count > 0).then_some((i, s.expanded.contains(&i))),
                cells,
            )
        }
        Row::Object(i, depth) => {
            let node = &h.dominators[i];
            let expand =
                (s.mode == Mode::Graph && s.query.trim().is_empty() && !node.children.is_empty())
                    .then_some((i, !s.expanded.contains(&i)));
            let cells = if compare {
                // Only classes have cross-snapshot deltas. Expanded rows
                // describe a single instance in the current snapshot.
                vec![
                    cell(Column::Count, "1".into(), String::new()),
                    cell(
                        Column::Shallow,
                        format!("{} B", node.shallow_bytes),
                        String::new(),
                    ),
                    cell(
                        Column::Retained,
                        format!("{} B", node.retained_bytes),
                        String::new(),
                    ),
                ]
            } else {
                stats(
                    h,
                    None,
                    node.distance,
                    node.shallow_bytes,
                    node.retained_bytes,
                    node.native_bytes,
                    node.retained_native_bytes,
                )
            };
            (
                format!("heap-object-{i}"),
                object_label(node),
                depth,
                Some(i),
                expand,
                cells,
            )
        }
    };
    let selected = move || object.is_some() && inspector().with(|s| s.index == object);
    let mut title_cell = view()
        .w(px(Column::Constructor.width()))
        .pl(px(4. + depth.min(7) as f32 * 11.))
        .flex_row()
        .items_center()
        .child(
            text(match expand {
                Some((_, true)) => "▾",
                Some((_, false)) => "▸",
                _ => "",
            })
            .w(px(13.))
            .text_size(px(11.)),
        );
    title_cell = title_cell.child(text(title).truncate().flex_1().text_size(px(12.)));
    let mut line = button()
        .w_full()
        .h(px(21.))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .test_id(&id)
        .selected(selected)
        .bg(move || item_background(selected(), false))
        .hover(move |st| st.bg(move || item_background(selected(), true)))
        .on_press(move || {
            if object.is_some() {
                select(object);
            }
            if let Some((i, _)) = expand {
                options().update(|s| {
                    if !s.expanded.remove(&i) {
                        s.expanded.insert(i);
                    }
                });
            }
        })
        .child(title_cell);
    if let Some((_, open)) = expand {
        line = line.expanded(Some(open));
    }
    for value in metrics {
        line = line.child(value);
    }
    with_context_menu(line, row_menu(h, row)).into_element()
}

fn stats(
    h: &Heap,
    count: Option<u64>,
    distance: Option<u32>,
    shallow: u64,
    retained: u64,
    native: u64,
    retained_native: u64,
) -> Vec<View> {
    let mut cells = Vec::with_capacity(6);
    cells.push(cell(
        Column::Count,
        count.map(|v| v.to_string()).unwrap_or_default(),
        count.map(|v| percent(v, h.objects)).unwrap_or_default(),
    ));
    cells.push(cell(
        Column::Distance,
        distance.map_or_else(|| "—".to_owned(), |d| d.to_string()),
        String::new(),
    ));
    for (col, value, total) in [
        (Column::Shallow, shallow, h.shallow_bytes),
        (Column::Retained, retained, h.shallow_bytes),
        (Column::Native, native, h.native_bytes),
        (Column::RetainedNative, retained_native, h.native_bytes),
    ] {
        let (label, share) = size(value, total);
        cells.push(cell(col, label, share));
    }
    cells
}

pub(super) fn table(h: &Heap, s: &Options) -> AnyElement {
    if s.mode.compares() && !h.compared {
        return empty("heap_view.no_detail").into_element();
    }
    let limit = PAGE * (s.pages + 1);
    let rows = visible(h, s, limit + 1);
    if rows.is_empty() {
        return empty("heap_view.no_data").into_element();
    }
    let columns = if s.mode.compares() { DELTAS } else { STATS };
    let width = columns.iter().map(|c| c.width()).sum::<f32>();
    let mut body = view().w_full().flex_col();
    for &row in rows.iter().take(limit) {
        body = body.child(line(row, h, s));
    }
    if rows.len() > limit {
        body = body.child(secondary_button(tr("panels.profiler_more"), || {
            options().update(|s| s.pages += 1)
        }));
    }
    scroll()
        .horizontal()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .child(
            view()
                .min_w(px(width))
                .w_full()
                .h_full()
                .flex_shrink_0()
                .flex_col()
                .child(header(columns, s))
                .child(scroll().w_full().flex_1().min_h(px(0.)).child(body)),
        )
        .into_element()
}
