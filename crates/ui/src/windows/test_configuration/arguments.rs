//! The test runner has one value for each Hypium tag. Restrict each
//! dropdown to supported values and stage all edits until the child accepts.
use super::*;
use crate::controls::select_trigger;

const TAGS: [&str; 3] = ["level", "size", "testType"];
fn choices(name: &str) -> &'static [&'static str] {
    match name {
        "level" => &["0", "1", "2", "3", "4"],
        "size" => &["small", "medium", "large"],
        "testType" => &[
            "compatibility",
            "function",
            "global",
            "performance",
            "power",
            "reliability",
            "resilience",
            "safety",
            "security",
            "standard",
            "user",
        ],
        _ => &[],
    }
}

#[derive(Default, Clone)]
struct Table {
    rows: Vec<(&'static str, String)>,
    active: usize,
}
impl Table {
    fn read(options: &TestOptions) -> Self {
        Self {
            rows: TAGS
                .into_iter()
                .zip([&options.level, &options.size, &options.test_type])
                .filter_map(|(name, value)| Some((name, value.clone()?)))
                .collect(),
            active: 0,
        }
    }
    fn write(&self, o: &mut TestOptions) {
        let value = |name: &str| {
            self.rows
                .iter()
                .find(|row| row.0 == name)
                .map(|row| row.1.clone())
        };
        o.level = value("level");
        o.size = value("size");
        o.test_type = value("testType");
    }
    fn keys(&self, index: usize) -> Vec<&'static str> {
        TAGS.into_iter()
            .filter(|k| {
                !self
                    .rows
                    .iter()
                    .enumerate()
                    .any(|(i, row)| i != index && row.0 == *k)
            })
            .collect()
    }
    fn add(&mut self) {
        let index = self.rows.len();
        if let Some(key) = self.keys(index).first() {
            self.active = index;
            self.rows.push((key, String::new()));
        }
    }
    fn remove(&mut self) {
        if self.active < self.rows.len() {
            self.rows.remove(self.active);
            self.active = self.active.min(self.rows.len().saturating_sub(1));
        }
    }
    fn set(&mut self, index: usize, key: bool, value: &str) {
        if key {
            if let Some(name) = self.keys(index).into_iter().find(|k| *k == value)
                && let Some(row) = self.rows.get_mut(index)
                && row.0 != name
            {
                *row = (name, String::new());
            }
        } else if let Some(row) = self.rows.get_mut(index)
            && choices(row.0).contains(&value)
        {
            row.1 = value.into();
        }
    }
    fn valid(&self) -> bool {
        self.rows
            .iter()
            .all(|r| choices(r.0).contains(&r.1.as_str()))
    }
}
fn table() -> Signal<Table> {
    crate::projects::local()
}
fn edit() {
    table().set(Table::read(&profile().options));
    editor().update(|d| d.child = Some(Child::Arguments));
}
fn accept() {
    if table().with_untracked(Table::valid) {
        let staged = table().get_untracked();
        update(|p| staged.write(&mut p.options));
        close_child();
    }
}
fn column(i: usize, key: bool) -> impl IntoElement {
    let anchor = element_ref();
    let name = if key {
        "run_config.name"
    } else {
        "run_config.value"
    };
    let current = move || {
        table().with(|t| {
            t.rows.get(i).map(|(k, v)| {
                if key {
                    SharedString::from(*k)
                } else {
                    SharedString::from(v.clone())
                }
            })
        })
    };
    nsh_base::select()
        .test_id(&format!("test-arg-{i}-{key}"))
        .w(relative(0.5))
        .cover(false)
        .accessibility_label(tr(name))
        .on_open(move || {
            table().update(|t| t.active = i);
            nsh_core::element::after_render(move || anchor.focus());
        })
        .items(move || {
            table().with(|t| {
                let values = if key {
                    t.keys(i)
                } else {
                    t.rows
                        .get(i)
                        .map(|r| choices(r.0).to_vec())
                        .unwrap_or_default()
                };
                values
                    .into_iter()
                    .map(|v| nsh_base::SelectItem::new(v, v))
                    .collect::<Vec<_>>()
            })
        })
        .value(current)
        .trigger(
            select_trigger()
                .element_ref(&anchor)
                .h(px(26.))
                .w_full()
                .child(
                    text(move || current().unwrap_or_default())
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(13.)),
                )
                .child(lucide_icon(Lucide::ChevronDown, 12., || {
                    color(theme().muted_foreground)
                })),
        )
        .popup_style(|s| {
            s.p_1()
                .min_w(px(132.))
                .bg(|| theme().popover)
                .rounded_md()
                .border_1()
                .border_color(|| theme().border)
                .shadow_md()
        })
        .item_class("focus:bg-accent hover:bg-accent")
        .render_item(|e: &nsh_base::SelectEntry| {
            text(e.title.clone()).text_size(px(13.)).px_2().py_1()
        })
        .on_change(move |value: &Option<SharedString>| {
            if let Some(v) = value {
                table().update(|t| t.set(i, key, v));
            }
        })
}
fn dialog() -> View {
    crate::modals::dismiss_on_escape(close_child);
    let empty = || table().with(|t| t.rows.is_empty());
    let full = || table().with(|t| t.rows.len() == TAGS.len());
    let invalid = || !table().with(Table::valid);
    view()
        .size_full()
        .flex_col()
        .min_h(px(0.))
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(title("test_configuration.args"))
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .px_3()
                .flex_col()
                .child(
                    view()
                        .flex_col()
                        .w_full()
                        .flex_1()
                        .min_h(px(0.))
                        .border_1()
                        .border_color(|| theme().border)
                        .child(
                            view()
                                .w_full()
                                .h(px(27.))
                                .flex_row()
                                .items_center()
                                .child(
                                    icon_button(
                                        Lucide::Plus,
                                        tr("test_configuration.add_arg"),
                                        || false,
                                        || table().update(Table::add),
                                    )
                                    .test_id("test-arg-add")
                                    .disabled(full)
                                    .style_when(full, |s| s.opacity(0.4)),
                                )
                                .child(
                                    icon_button(
                                        Lucide::Minus,
                                        tr("test_configuration.remove_arg"),
                                        || false,
                                        || table().update(Table::remove),
                                    )
                                    .test_id("test-arg-remove")
                                    .disabled(empty)
                                    .style_when(empty, |s| s.opacity(0.4)),
                                ),
                        )
                        .child(
                            view()
                                .w_full()
                                .flex_row()
                                .h(px(25.))
                                .items_center()
                                .border_t_1()
                                .border_b_1()
                                .border_color(|| theme().border)
                                .children(["run_config.name", "run_config.value"].map(|k| {
                                    text(tr(k))
                                        .text_size(px(13.))
                                        .w(relative(0.5))
                                        .px_2()
                                        .into_element()
                                })),
                        )
                        .child(when(empty, || {
                            view().flex_1().items_center().justify_center().child(
                                text(tr("test_configuration.no_args"))
                                    .text_size(px(13.))
                                    .text_color(|| theme().muted_foreground),
                            )
                        }))
                        .child(each(
                            || table().with(|t| (0..t.rows.len()).collect::<Vec<_>>()),
                            |i| *i,
                            |row, _| {
                                let i = row.get_untracked();
                                view()
                                    .w_full()
                                    .h(px(29.))
                                    .flex_row()
                                    .items_center()
                                    .style_when(
                                        move || table().with(|t| t.active == i),
                                        |s| s.bg(|| theme().ring.opacity(0.16)),
                                    )
                                    .child(column(i, true))
                                    .child(column(i, false))
                            },
                        )),
                ),
        )
        .child(
            buttons()
                .child(
                    secondary_button(tr("modals.cancel"), close_child).test_id("test-arg-cancel"),
                )
                .child(
                    primary_button(tr("modals.ok"), accept)
                        .test_id("test-arg-ok")
                        .disabled(invalid)
                        .style_when(invalid, |s| s.opacity(0.45)),
                ),
        )
}
pub(super) fn window() -> impl IntoElement {
    tool_window(
        "test-configuration-args",
        WindowKind::Dialog,
        (400., 300.),
        tr_string("test_configuration.args"),
        || editor().with(|d| d.child == Some(Child::Arguments)),
        |opened| {
            if !opened {
                close_child()
            }
        },
        dialog,
    )
}
pub(super) fn parameters() -> View {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(when(
            || profile().kind == TestKind::OhosInstrumentTest,
            || {
                view()
                    .w_full()
                    .flex_col()
                    .gap_2()
                    .child(section("test_configuration.parameters"))
                    .child(form_row(
                        "test_configuration.timeout",
                        text_field()
                            .test_id("test-timeout")
                            .h(px(27.))
                            .w(px(145.))
                            .max_w(relative(1.))
                            .value(|| profile().timeout)
                            .on_change(|v: &str| update(|p| p.timeout = v.into())),
                    ))
                    .child(form_row(
                        "test_configuration.stress",
                        view()
                            .flex_row()
                            .w_full()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                text_field()
                                    .test_id("test-stress")
                                    .w(px(145.))
                                    .max_w(relative(1.))
                                    .h(px(27.))
                                    .value(|| profile().stress)
                                    .on_change(|v: &str| update(|p| p.stress = v.into())),
                            )
                            .child(option_checkbox(
                                "test_configuration.random",
                                || profile().options.random,
                                |v| update(|p| p.options.random = v),
                            )),
                    ))
            },
        ))
        .child(form_row(
            "test_configuration.args",
            button()
                .test_id("test-args")
                .accessibility_label(tr("test_configuration.args"))
                .w_full()
                .flex_row()
                .items_center()
                .h(px(27.))
                .px_2()
                .bg(|| theme().background)
                .border_1()
                .border_color(|| theme().input)
                .hover(|s| s.border_color(|| theme().ring))
                .on_press(edit)
                .child(
                    text(|| {
                        Table::read(&profile().options)
                            .rows
                            .into_iter()
                            .map(|(k, v)| format!("{k}={v}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(13.)),
                )
                .child(lucide_icon(Lucide::FileText, 14., || {
                    color(theme().muted_foreground)
                })),
        ))
}

#[test]
fn arguments_are_staged_with_one_supported_value_per_tag() {
    let mut table = Table::default();
    table.add();
    assert!(!table.valid());
    table.set(0, false, "4");
    table.add();
    table.set(1, false, "small");
    table.set(1, true, "level");
    assert_eq!(table.rows[1].0, "size");
    table.set(1, true, "testType");
    assert!(!table.valid());
    table.set(1, false, "function");
    let mut options = TestOptions::default();
    table.write(&mut options);
    assert_eq!(options.level.as_deref(), Some("4"));
    assert_eq!(options.test_type.as_deref(), Some("function"));
    assert_eq!(options.size, None);
    table.remove();
    assert_eq!(options.test_type.as_deref(), Some("function"));
    table.write(&mut options);
    assert_eq!(options.test_type, None);
}
