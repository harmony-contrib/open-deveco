use super::*;
use open_deveco_core::model::TodoEffect;

pub(super) fn validate(rules: &TodoRules) -> Result<(), String> {
    let mut patterns = HashSet::new();
    for rule in &rules.rules {
        if rule.pattern.trim().is_empty()
            || !patterns.insert(&rule.pattern)
            || !valid_bg(&rule.foreground)
            || !valid_bg(&rule.background)
            || !valid_bg(&rule.stripe)
            || !valid_bg(&rule.effect_color)
        {
            return Err(nsh_core::t!("customization.bad_pattern"));
        }
        regex::Regex::new(&store::todo::pattern(rule).pattern).map_err(|err| err.to_string())?;
    }
    let mut names = HashSet::new();
    for filter in &rules.filters {
        if filter.name.trim().is_empty()
            || !names.insert(filter.name.trim().to_lowercase())
            || filter.patterns.is_empty()
            || !filter.patterns.iter().all(|p| patterns.contains(p))
        {
            return Err(nsh_core::t!("customization.bad_filter"));
        }
    }
    Ok(())
}

fn project_rules() -> Result<TodoRules, String> {
    let root = store::current_project_root();
    if root.as_os_str().is_empty() {
        return Ok(TodoRules::default());
    }
    let patterns = app_services()
        .project
        .load_todo_patterns(&root)
        .map_err(|err| err.to_string())?;
    let rules = patterns
        .into_iter()
        .map(|p| TodoRule {
            pattern: if p.regex {
                p.pattern
            } else {
                format!(r"\b{}\b.*", regex::escape(&p.pattern.to_ascii_lowercase()))
            },
            case_sensitive: p.regex,
            ..Default::default()
        })
        .collect();
    Ok(TodoRules {
        rules,
        ..Default::default()
    })
}

fn update_rule(rules: &mut TodoRules, index: Option<usize>, rule: TodoRule) {
    if let Some(i) = index {
        let old = std::mem::replace(&mut rules.rules[i], rule);
        for filter in &mut rules.filters {
            for pattern in &mut filter.patterns {
                if pattern == &old.pattern {
                    *pattern = rules.rules[i].pattern.clone();
                }
            }
        }
    } else {
        rules.rules.push(rule);
    }
}

#[test]
fn renaming_a_pattern_keeps_filters_linked_to_it() {
    let mut rules = TodoRules::default();
    let mut replacement = rules.rules[1].clone();
    rules.filters.push(TodoFilter {
        name: "Review".into(),
        patterns: vec![replacement.pattern.clone()],
    });
    replacement.pattern = r"\bBUG\b.*".to_string();
    update_rule(&mut rules, Some(1), replacement);
    assert_eq!(rules.filters[0].patterns, [r"\bBUG\b.*"]);
    validate(&rules).unwrap();
}

fn icon(icon: TodoIcon) -> SharedString {
    match icon {
        TodoIcon::Check => "✓",
        TodoIcon::Question => "?",
        TodoIcon::Important => "!",
    }
    .into()
}

#[derive(Clone, Copy)]
struct List {
    base: Signal<TodoRules>,
    filters: bool,
    selected: Signal<usize>,
    open: Signal<bool>,
    editing: Signal<Option<usize>>,
}

impl List {
    fn new(base: Signal<TodoRules>, filters: bool) -> Self {
        Self {
            base,
            filters,
            selected: signal(0),
            open: signal(false),
            editing: signal(None),
        }
    }
    fn rules(self) -> TodoRules {
        draft(|c| c.todo.clone()).unwrap_or_else(|| self.base.get())
    }
    fn len(self) -> usize {
        let rules = self.rules();
        if self.filters {
            rules.filters.len()
        } else {
            rules.rules.len()
        }
    }
    fn remove(self) {
        let i = self.selected.get_untracked();
        let mut rules = self.rules();
        if self.filters {
            if i >= rules.filters.len() {
                return;
            }
            rules.filters.remove(i);
        } else {
            if i >= rules.rules.len() {
                return;
            }
            let old = rules.rules.remove(i);
            for filter in &mut rules.filters {
                filter.patterns.retain(|p| p != &old.pattern);
            }
            rules.filters.retain(|filter| !filter.patterns.is_empty());
        }
        edit(|c| c.todo = Some(rules));
    }
    fn begin(self, editing: bool) {
        self.editing
            .set(editing.then(|| self.selected.get_untracked()));
        self.open.set(true);
    }
    fn title(self) -> &'static str {
        match (self.filters, self.editing.get().is_some()) {
            (true, false) => "customization.add_filter",
            (true, true) => "customization.edit_filter",
            (false, false) => "customization.add_pattern",
            (false, true) => "customization.edit_pattern",
        }
    }
    fn header(self) -> View {
        let head = view()
            .w_full()
            .px_2()
            .min_w(px(0.))
            .flex_row()
            .gap_2()
            .bg(|| theme().sidebar)
            .py_1();
        if self.filters {
            head.child(
                text(tr("customization.name"))
                    .w(px(170.))
                    .text_size(px(12.)),
            )
            .child(
                text(tr("customization.patterns"))
                    .flex_1()
                    .text_size(px(12.)),
            )
        } else {
            head.child(text(tr("customization.icon")).w(px(48.)).text_size(px(12.)))
                .child(
                    text(tr("customization.case_sensitive"))
                        .w(px(136.))
                        .text_size(px(12.)),
                )
                .child(
                    text(tr("customization.pattern"))
                        .flex_1()
                        .text_size(px(12.)),
                )
        }
    }
    fn rows(self) -> impl IntoElement {
        let navigation = crate::controls::rows::Rows::new();
        let source = computed(move || self.rules());
        dynamic(move || {
            let mut rows = view().w_full().min_w(px(0.)).flex_col();
            let rules = source.get();
            let count = if self.filters {
                rules.filters.len()
            } else {
                rules.rules.len()
            };
            for i in 0..count {
                let anchor = element_ref();
                navigation.bind(move || i, 0, anchor, || None, || {});
                let focused = signal(false);
                anchor.on_focus_in(move || {
                    self.selected.set(i);
                    focused.set(true);
                });
                anchor.on_focus_out(move || focused.set(false));
                effect(move || {
                    if focused.get() {
                        nsh_core::element::on_key_with(
                            "enter",
                            nsh_core::element::KeyOptions {
                                for_focus: true,
                                ..Default::default()
                            },
                            move |_| self.begin(true),
                        );
                    }
                });
                let selected = move || self.selected.get() == i;
                let mut entry = view()
                    .element_ref(&anchor)
                    .focusable(true)
                    .role(AccessibilityRole::Button)
                    .w_full()
                    .min_w(px(0.))
                    .h(px(26.))
                    .px_2()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .style_when(selected, |s| s.bg(|| theme().accent))
                    .hover(|s| s.bg(|| theme().sidebar_accent))
                    .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
                    .on_press(move |event: &PressEvent| {
                        anchor.focus();
                        self.selected.set(i);
                        if event.clicks >= 2 || event.clicks == 0 {
                            self.begin(true);
                        }
                    });
                if self.filters {
                    let filter = &rules.filters[i];
                    entry = entry
                        .label(SharedString::from(filter.name.clone()))
                        .child(
                            text(filter.name.clone())
                                .w(px(170.))
                                .truncate()
                                .text_size(px(12.)),
                        )
                        .child(
                            text(filter.patterns.join(", "))
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.)),
                        );
                } else {
                    let rule = &rules.rules[i];
                    entry = entry
                        .label(SharedString::from(rule.pattern.clone()))
                        .child(text(icon(rule.icon)).w(px(48.)).text_size(px(13.)))
                        .child(
                            text(if rule.case_sensitive { "✓" } else { "–" })
                                .w(px(136.))
                                .text_size(px(12.)),
                        )
                        .child(
                            text(rule.pattern.clone())
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.)),
                        );
                }
                rows = rows.child(entry);
            }
            rows
        })
    }
    fn render(self) -> impl IntoElement {
        let (name, id) = if self.filters {
            ("customization.filters", "todo-filter-add")
        } else {
            ("customization.patterns", "todo-pattern-add")
        };
        let len = computed(move || self.len());
        effect(move || {
            let count = len.get();
            if self.selected.get_untracked() >= count {
                self.selected.set(count.saturating_sub(1));
            }
        });
        column()
            .child(
                row()
                    .child(
                        text(tr(name))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        icon_button(
                            Lucide::Plus,
                            tr(if self.filters {
                                "customization.add_filter"
                            } else {
                                "customization.add_pattern"
                            }),
                            || false,
                            move || self.begin(false),
                        )
                        .test_id(id)
                        .disabled(move || self.filters && self.rules().rules.is_empty()),
                    )
                    .child(
                        icon_button(
                            Lucide::Trash,
                            tr("customization.remove"),
                            || false,
                            move || self.remove(),
                        )
                        .disabled(move || len.get() == 0),
                    )
                    .child(
                        icon_button(
                            Lucide::Pencil,
                            tr(if self.filters {
                                "customization.edit_filter"
                            } else {
                                "customization.edit_pattern"
                            }),
                            || false,
                            move || self.begin(true),
                        )
                        .disabled(move || len.get() == 0),
                    ),
            )
            .child(self.header())
            .child(table(self.rows(), 122.))
    }
    fn child_window(self) -> impl IntoElement {
        tool_window(
            if self.filters {
                "settings-todo-filter"
            } else {
                "settings-todo-pattern"
            },
            WindowKind::Dialog,
            if self.filters {
                (344., 205.)
            } else {
                (349., 493.)
            },
            move || nsh_core::t!(self.title()),
            move || self.open.get(),
            move |open| self.open.set(open),
            move || self.dialog(),
        )
        .restore_bounds(false)
    }
    fn dialog(self) -> impl IntoElement {
        let close = move || self.open.set(false);
        crate::modals::dismiss_on_escape(close);
        let rules = untracked(|| self.rules());
        let index = self.editing.get_untracked();
        let rule = signal(
            index
                .and_then(|i| rules.rules.get(i).cloned())
                .unwrap_or_default(),
        );
        let filter = signal(
            index
                .and_then(|i| rules.filters.get(i).cloned())
                .unwrap_or_default(),
        );
        let attempted = signal(false);
        let pending = move || {
            let mut rules = self.rules();
            if self.filters {
                let mut value = filter.get();
                value.name = value.name.trim().to_owned();
                if let Some(i) = index {
                    rules.filters[i] = value;
                } else {
                    rules.filters.push(value);
                }
            } else {
                let mut value = rule.get();
                value.pattern = value.pattern.trim().to_owned();
                update_rule(&mut rules, index, value);
            }
            validate(&rules).map(|()| rules)
        };
        let save = move || {
            let Ok(rules) = untracked(pending) else {
                attempted.set(true);
                return;
            };
            let i = index.unwrap_or_else(|| self.len());
            edit(|c| c.todo = Some(rules));
            self.selected.set(i);
            close();
        };
        let content = if self.filters {
            filter_body(filter, rules).into_element()
        } else {
            pattern_body(rule).into_element()
        };
        view()
            .size_full()
            .flex_col()
            .bg(|| theme().background)
            .child(window_title_bar(Lucide::Pencil, tr(self.title()), None))
            .child(scroll().w_full().flex_1().min_h(px(0.)).child(
                column().p_3().child(content).child(error(move || {
                    if attempted.get() {
                        pending().err()
                    } else {
                        None
                    }
                })),
            ))
            .child(
                row()
                    .p_3()
                    .justify_end()
                    .child(
                        secondary_button(tr("modals.cancel"), close).test_id("todo-dialog-cancel"),
                    )
                    .child(primary_button(tr("modals.ok"), save).test_id("todo-dialog-ok")),
            )
    }
}

fn filter_body(filter: Signal<TodoFilter>, rules: TodoRules) -> impl IntoElement {
    let name = element_ref();
    nsh_core::element::after_render(move || name.focus());
    let mut list = column()
        .child(
            row()
                .child(text(tr("customization.name")).text_size(px(13.)))
                .child(
                    text_field()
                        .test_id("customization.name")
                        .element_ref(&name)
                        .auto_focus(true)
                        .flex_1()
                        .min_w(px(120.))
                        .value(move || filter.get().name)
                        .on_change(move |v: &str| filter.update(|f| f.name = v.to_owned())),
                ),
        )
        .child(hint("customization.patterns"));
    for rule in rules.rules {
        let label = rule.pattern.clone();
        let check = label.clone();
        let value = rule.pattern;
        list = list.child(crate::controls::labeled_checkbox(
            move || label.clone().into(),
            move || filter.with(|f| f.patterns.contains(&check)),
            move |v| {
                filter.update(|f| {
                    f.patterns.retain(|p| p != &value);
                    if v {
                        f.patterns.push(value.clone());
                    }
                })
            },
        ));
    }
    list
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Attribute {
    Foreground,
    Background,
    Stripe,
    Effects,
}

impl Attribute {
    fn key(self) -> &'static str {
        match self {
            Self::Foreground => "customization.foreground",
            Self::Background => "customization.background",
            Self::Stripe => "customization.stripe",
            Self::Effects => "customization.effects",
        }
    }
    fn value(self, r: &TodoRule) -> &str {
        match self {
            Self::Foreground => &r.foreground,
            Self::Background => &r.background,
            Self::Stripe => &r.stripe,
            Self::Effects => &r.effect_color,
        }
    }
    fn set(self, r: &mut TodoRule, value: String) {
        match self {
            Self::Foreground => r.foreground = value,
            Self::Background => r.background = value,
            Self::Stripe => r.stripe = value,
            Self::Effects => r.effect_color = value,
        }
    }
    fn initial(self) -> &'static str {
        if matches!(self, Self::Foreground | Self::Stripe) {
            "#1E754F"
        } else {
            "#FFFFFF"
        }
    }
}
fn toggle_defaults(r: &mut TodoRule, defaults: bool) {
    r.custom_colors = !defaults;
    r.bold = !defaults;
    r.italic = false;
    r.effect = TodoEffect::default();
    for attr in [
        Attribute::Foreground,
        Attribute::Background,
        Attribute::Stripe,
        Attribute::Effects,
    ] {
        let active = !defaults && matches!(attr, Attribute::Foreground | Attribute::Stripe);
        attr.set(
            r,
            if active {
                attr.initial().to_owned()
            } else {
                String::new()
            },
        );
    }
}

fn effect_label(effect: TodoEffect) -> SharedString {
    tr(match effect {
        TodoEffect::Underline => "customization.underscored",
        TodoEffect::BoldUnderline => "customization.thick",
        TodoEffect::Wave => "customization.wave",
        TodoEffect::Border => "customization.border",
        TodoEffect::Strikeout => "customization.strike",
        TodoEffect::Dotted => "customization.dotted",
        TodoEffect::Faded => "customization.faded",
    })()
}

fn attribute_toggle(
    key: &'static str,
    rule: Signal<TodoRule>,
    checked: impl Fn() -> bool + 'static,
    set: impl Fn(bool) + 'static,
) -> impl IntoElement {
    crate::controls::state_checkbox(
        tr(key),
        move || {
            if checked() {
                nsh_core::Checked::True
            } else {
                nsh_core::Checked::False
            }
        },
        move || !rule.with(|r| r.custom_colors),
        set,
    )
}
// Arrow keys update the selected effect in the dialog draft immediately.
// Dismissing this list preserves that choice until the parent is cancelled.
fn effect_menu(rule: Signal<TodoRule>) -> impl IntoElement {
    use TodoEffect::*;
    const ITEMS: [TodoEffect; 7] = [
        Underline,
        BoldUnderline,
        Wave,
        Border,
        Strikeout,
        Dotted,
        Faded,
    ];
    let anchor = element_ref();
    let shown = signal(false);
    let disabled = move || rule.with(|r| !r.custom_colors || r.effect_color.is_empty());
    view()
        .w_full()
        .max_w(px(284.))
        .flex_row()
        .justify_end()
        .child(
            view()
                .element_ref(&anchor)
                .relative()
                .child(
                    button()
                        .test_id("todo-effect")
                        .flex_row()
                        .disabled(disabled)
                        .w(px(198.))
                        .h(px(27.))
                        .px_2()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(|| theme().border)
                        .items_center()
                        .on_press(move || shown.set(true))
                        .child(
                            text(move || effect_label(rule.get().effect))
                                .flex_1()
                                .text_size(px(12.))
                                .text_color(move || {
                                    if disabled() {
                                        theme().muted_foreground
                                    } else {
                                        theme().foreground
                                    }
                                }),
                        )
                        .child(lucide_icon(Lucide::ChevronDown, 13., || {
                            color(theme().muted_foreground)
                        })),
                )
                .child(when(
                    move || shown.get() && !disabled(),
                    move || {
                        for (key, forward) in [("up", false), ("down", true)] {
                            crate::controls::popup_key(key, move || {
                                rule.update(|r| {
                                    let i = ITEMS
                                        .iter()
                                        .position(|v| *v == r.effect)
                                        .unwrap_or_default();
                                    let step = if forward { 1 } else { ITEMS.len() - 1 };
                                    r.effect = ITEMS[(i + step) % ITEMS.len()];
                                })
                            });
                        }
                        for key in ["escape", "enter"] {
                            crate::controls::popup_key(key, move || shown.set(false));
                        }
                        let mut list = view().flex_col().w(px(198.)).p_1();
                        for effect in ITEMS {
                            let selected = move || rule.with(|r| r.effect == effect);
                            list = list.child(
                                button()
                                    .w_full()
                                    .h(px(24.))
                                    .px_2()
                                    .items_center()
                                    .justify_start()
                                    .selected(selected)
                                    .bg(move || crate::controls::item_background(selected(), false))
                                    .hover(|s| s.bg(|| theme().accent))
                                    .on_press(move || {
                                        rule.update(|r| r.effect = effect);
                                        shown.set(false);
                                    })
                                    .child(text(move || effect_label(effect)).text_size(px(12.))),
                            );
                        }
                        crate::controls::popup(Placement::Bottom)
                            .default_open(true)
                            .anchor(anchor)
                            .on_close(move || shown.set(false))
                            .trigger(view().absolute().size(px(1.)))
                            .child(list)
                    },
                )),
        )
}
fn pattern_body(rule: Signal<TodoRule>) -> impl IntoElement {
    use Attribute::*;
    let active = signal(None::<Attribute>);
    let picked = signal(Hsla::parse_hex("#FFFFFF").unwrap());
    let cancel = move || active.set(None);
    let mut colors = column();
    let defaults = move || rule.with(|r| !r.custom_colors);
    for attr in [Foreground, Background, Stripe, Effects] {
        let enabled = move || rule.with(|r| !attr.value(r).is_empty());
        let remembered = signal(rule.with_untracked(|r| {
            let original = attr.value(r);
            if original.is_empty() {
                attr.initial().to_owned()
            } else {
                original.to_owned()
            }
        }));
        let line = row()
            .child(view().w(px(190.)).child(attribute_toggle(
                attr.key(),
                rule,
                enabled,
                move |checked| {
                    rule.update(|r| {
                        attr.set(
                            r,
                            if checked {
                                remembered.get_untracked()
                            } else {
                                String::new()
                            },
                        )
                    });
                },
            )))
            .child(
                button()
                    .test_id(&format!("todo-color-{}", attr.key()))
                    .w(px(86.))
                    .h(px(24.))
                    .items_center()
                    .justify_center()
                    .child(
                        text(move || {
                            rule.with(|r| attr.value(r).trim_start_matches('#').to_uppercase())
                        })
                        .text_size(px(12.))
                        .text_color(move || {
                            rule.with(|r| {
                                if Hsla::parse_hex(attr.value(r))
                                    .is_ok_and(|c| c.luminance() > 0.18)
                                {
                                    Hsla::parse_hex("#000000").unwrap()
                                } else {
                                    Hsla::parse_hex("#FFFFFF").unwrap()
                                }
                            })
                        }),
                    )
                    .rounded(px(3.))
                    .border_1()
                    .border_color(|| theme().border)
                    .accessibility_label(tr(attr.key()))
                    .disabled(move || defaults() || !enabled())
                    .bg(move || {
                        rule.with(|r| {
                            Hsla::parse_hex(attr.value(r))
                                .map(Into::into)
                                .unwrap_or_else(|_| theme().muted)
                        })
                    })
                    .on_press(move || {
                        if let Ok(value) = Hsla::parse_hex(attr.value(&rule.get_untracked())) {
                            picked.set(value);
                            active.set(Some(attr));
                        }
                    }),
            );
        colors = colors.child(line);
        if attr == Effects {
            colors = colors.child(effect_menu(rule));
        }
        colors = colors.child(when(
            move || active.get() == Some(attr),
            move || {
                tool_window(
                    "settings-todo-color",
                    WindowKind::Dialog,
                    (486., 338.),
                    || nsh_core::t!("editor.choose_color"),
                    move || active.get() == Some(attr),
                    move |open| {
                        if !open {
                            cancel()
                        }
                    },
                    move || {
                        view()
                            .size_full()
                            .flex_col()
                            .bg(|| theme().background)
                            .child(window_title_bar(
                                Lucide::Pencil,
                                tr("editor.choose_color"),
                                None,
                            ))
                            .child(crate::editor::gutter::opaque_picker(
                                picked,
                                cancel,
                                move || {
                                    let value = picked.get_untracked().to_hex();
                                    remembered.set(value.clone());
                                    rule.update(|r| attr.set(r, value));
                                    cancel();
                                },
                            ))
                    },
                )
            },
        ));
    }
    let name = element_ref();
    nsh_core::element::after_render(move || name.focus());
    column()
        .child(
            row()
                .child(text(tr("customization.pattern")).text_size(px(13.)))
                .child(
                    text_field()
                        .test_id("customization.pattern")
                        .element_ref(&name)
                        .auto_focus(true)
                        .flex_1()
                        .min_w(px(120.))
                        .value(move || rule.get().pattern)
                        .on_change(move |v: &str| rule.update(|r| r.pattern = v.to_owned())),
                ),
        )
        .child(
            row()
                .child(text(tr("customization.icon")).w(px(80.)))
                .child(choices(
                    "customization.icon",
                    [TodoIcon::Check, TodoIcon::Question, TodoIcon::Important],
                    icon,
                    move || rule.get().icon,
                    move |v| rule.update(|r| r.icon = v),
                )),
        )
        .child(option_checkbox(
            "customization.case_sensitive",
            move || rule.get().case_sensitive,
            move |v| rule.update(|r| r.case_sensitive = v),
        ))
        .child(option_checkbox(
            "customization.default_colors",
            defaults,
            move |v| rule.update(|r| toggle_defaults(r, v)),
        ))
        .child(
            view()
                .flex_col()
                .w_full()
                .child(
                    row()
                        .child(attribute_toggle(
                            "customization.bold",
                            rule,
                            move || rule.get().bold,
                            move |v| rule.update(|r| r.bold = v),
                        ))
                        .child(attribute_toggle(
                            "customization.italic",
                            rule,
                            move || rule.get().italic,
                            move |v| rule.update(|r| r.italic = v),
                        )),
                )
                .child(colors),
        )
}

#[test]
fn resetting_pattern_colors_restores_the_scheme_and_clears_custom_effects() {
    let mut r = TodoRule::default();
    toggle_defaults(&mut r, false);
    assert!(r.bold && r.custom_colors && r.stripe == r.foreground);
    r.effect_color = "#123456".into();
    r.effect = TodoEffect::Wave;
    toggle_defaults(&mut r, true);
    assert_eq!(r, TodoRule::default());
}
pub(super) fn page() -> impl IntoElement {
    let mut problem = None;
    let base = signal(project_rules().unwrap_or_else(|e| {
        problem = Some(e);
        TodoRules::default()
    }));
    let problem = signal(problem);
    let patterns = List::new(base, false);
    let filters = List::new(base, true);
    column()
        .child(error(move || problem.get()))
        .child(option_checkbox(
            "customization.multiline",
            move || patterns.rules().multiline,
            move |v| {
                let mut rules = patterns.rules();
                rules.multiline = v;
                edit(|p| p.todo = Some(rules));
            },
        ))
        .child(patterns.render())
        .child(filters.render())
        .child(
            row().child(
                secondary_button(tr("customization.project_rules"), || {
                    edit(|c| c.todo = None)
                })
                .disabled(|| draft(|c| c.todo.is_none())),
            ),
        )
        .child(patterns.child_window())
        .child(filters.child_window())
}
