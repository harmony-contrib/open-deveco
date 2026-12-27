//! Shared for the device inspector and the SDK Previewer inspector. Keep
//! query and expansion outside the live frame so updates do not steal focus.
use super::*;

const GROUPS: [&str; 5] = [
    "inspector.common",
    "inspector.layout",
    "inspector.background",
    "inspector.text",
    "inspector.state",
];

fn group(key: &str) -> usize {
    let key = key.to_ascii_lowercase();
    for (index, prefixes) in [
        (
            1,
            &[
                "margin",
                "padding",
                "width",
                "height",
                "align",
                "position",
                "offset",
                "layout",
                "constraint",
                "flex",
                "size",
                "grid",
                "weight",
                "aspectratio",
                "direction",
                "anchor",
            ][..],
        ),
        (
            2,
            &[
                "background",
                "border",
                "shadow",
                "opacity",
                "blur",
                "foreground",
                "gradient",
            ][..],
        ),
        (
            3,
            &[
                "font",
                "text",
                "content",
                "line",
                "letter",
                "word",
                "decoration",
                "maxlines",
                "placeholder",
            ][..],
        ),
        (
            4,
            &[
                "state",
                "enabled",
                "checked",
                "focused",
                "selected",
                "pressed",
                "visibility",
                "hover",
            ][..],
        ),
    ] {
        if prefixes.iter().any(|prefix| key.starts_with(prefix)) {
            return index;
        }
    }
    0
}

#[derive(Clone, Copy)]
pub(in crate::panels) struct Filter {
    query: Signal<String>,
    collapsed: Signal<[bool; 5]>,
}
impl Filter {
    pub(in crate::panels) fn new() -> Self {
        Self {
            query: signal(String::new()),
            collapsed: signal([false; 5]),
        }
    }
    pub(in crate::panels) fn searching(self) -> bool {
        self.query.with(|s| !s.trim().is_empty())
    }
    pub(in crate::panels) fn matches(self, key: &str, value: &str) -> bool {
        let q = self.query.get().trim().to_lowercase();
        q.is_empty() || key.to_lowercase().contains(&q) || value.to_lowercase().contains(&q)
    }
    pub(in crate::panels) fn input(self) -> impl IntoElement {
        text_field()
            .test_id("inspector.attribute-search")
            .w_full()
            .label(tr("inspector.search_attributes"))
            .placeholder(tr_string("inspector.search_attributes"))
            .value(move || self.query.get())
            .on_change(move |v: &str| self.query.set(v.to_owned()))
    }
    pub(in crate::panels) fn groups(self, attrs: Vec<(String, String)>) -> impl IntoElement {
        let query = self.query.get().trim().to_lowercase();
        let mut buckets = [const { Vec::new() }; 5];
        for (k, v) in attrs {
            if k.to_lowercase().contains(&query) {
                buckets[group(&k)].push((k, v));
            }
        }
        let mut panel = view().w_full().flex_col().min_w(px(0.));
        if !query.is_empty() && buckets.iter().all(Vec::is_empty) {
            return panel.child(
                text(tr("inspector.no_attributes"))
                    .text_size(px(11.))
                    .text_color(|| theme().muted_foreground),
            );
        }
        let collapsed = self.collapsed.get();
        for (index, items) in buckets.into_iter().enumerate() {
            if items.is_empty() {
                continue;
            }
            let hidden = collapsed[index];
            panel = panel.child(
                button()
                    .test_id(&format!("inspector.attribute-group-{index}"))
                    .expanded(move || !hidden)
                    .flex_row()
                    .items_center()
                    .w_full()
                    .gap_1()
                    .h(px(24.))
                    .px_1()
                    .bg(|| theme().muted)
                    .hover(|s| s.bg(|| theme().accent))
                    .on_press(move || self.collapsed.update(|c| c[index] = !c[index]))
                    .child(lucide_icon(
                        if hidden {
                            Lucide::ChevronRight
                        } else {
                            Lucide::ChevronDown
                        },
                        12.,
                        || color(theme().muted_foreground),
                    ))
                    .child(
                        text(tr(GROUPS[index]))
                            .text_size(px(11.))
                            .text_color(|| theme().foreground),
                    ),
            );
            if !hidden {
                for (key, value) in items {
                    panel = panel.child(inspector_kv_row(key, value, false));
                }
            }
        }
        panel
    }
    pub(in crate::panels) fn box_model(self, node: &UiInspectorNode) -> impl IntoElement {
        let content = attribute_value(node, &["contentRect", "contentSize"])
            .unwrap_or_else(|| tr_string("inspector.content")());
        let mut diagram = view()
            .w_full()
            .items_center()
            .justify_center()
            .h(px(20.))
            .bg(|| theme().primary.opacity(0.16))
            .child(
                text(content)
                    .truncate()
                    .text_size(px(10.))
                    .text_color(|| theme().foreground),
            )
            .into_element();
        for (key, title, opacity) in [
            ("padding", "inspector.padding", 0.14),
            ("border", "inspector.border", 0.08),
            ("margin", "inspector.margin", 0.03),
        ] {
            let [top, right, bottom, left] = edges(node, key);
            let value = |label: String| {
                text(label)
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(10.))
                    .text_color(|| theme().foreground)
            };
            let mut group = view()
                .w_full()
                .flex_col()
                .px(px(2.))
                .items_center()
                .border_1()
                .border_dashed()
                .border_color(|| theme().border)
                .bg(move || theme().primary.opacity(opacity))
                .child(
                    button()
                        .test_id(&format!("inspector.box-{key}"))
                        .w_full()
                        .h(px(16.))
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(|| theme().accent))
                        .on_press(move || {
                            self.collapsed.set([false; 5]);
                            self.query.update(|s| {
                                *s = if s == key {
                                    String::new()
                                } else {
                                    key.to_owned()
                                }
                            });
                        })
                        .child(value(format!("{}  {top}", tr(title)()))),
                );
            group = group.child(
                view()
                    .flex_row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(value(left).max_w(relative(0.18)))
                    .child(view().flex_1().min_w(px(0.)).child(diagram))
                    .child(value(right).max_w(relative(0.18))),
            );
            diagram = group.child(value(bottom)).into_element();
        }
        diagram
    }
}

// ArkUI reports compound edge values as JSON or a single length. Preserve
// dimensions and units: physical canvas pixels cannot be subtracted from vp.
fn edges(node: &UiInspectorNode, key: &str) -> [String; 4] {
    let base = attribute_value(node, &[key]).unwrap_or_default();
    let parsed = serde_json::from_str::<serde_json::Value>(&base).ok();
    let value = parsed.as_ref().map(|v| v.get("width").unwrap_or(v));
    ["top", "right", "bottom", "left"].map(|side| {
        let mut title = side.to_owned();
        title[..1].make_ascii_uppercase();
        if let Some(v) = attribute_value(
            node,
            &[
                &format!("{key}-{side}"),
                &format!("{key}{title}"),
                &format!("{key}{title}Width"),
            ],
        ) {
            return v;
        }
        match value.map(|v| v.get(side).unwrap_or(v)) {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(serde_json::Value::Number(n)) => n.to_string(),
            None if !base.is_empty() => base.clone(),
            _ => "–".into(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn groups_and_edges_preserve_mixed_units_and_compound_values() {
        let n = UiInspectorNode {
            attributes: vec![
                ("margin".into(), r#"{"top":"8vp","bottom":"2%"}"#.into()),
                ("margin-left".into(), "1px".into()),
                ("padding".into(), "4vp".into()),
                ("border".into(), r#"{"width":{"right":"2px"}}"#.into()),
            ],
            ..Default::default()
        };
        assert_eq!(edges(&n, "margin"), ["8vp", "–", "2%", "1px"]);
        assert_eq!(edges(&n, "padding"), ["4vp"; 4]);
        assert_eq!(edges(&n, "border")[1], "2px");
        assert_eq!(
            ["id", "paddingTop", "backgroundColor", "fontSize", "enabled"].map(group),
            [0, 1, 2, 3, 4]
        );
    }
}
