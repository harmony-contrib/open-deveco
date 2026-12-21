//! Match offsets are relative to the source line, even in the filtered list.
use super::*;
use std::ops::Range;

#[derive(Clone, Copy)]
pub(super) struct Options {
    case: Signal<bool>,
    word: Signal<bool>,
    regex: Signal<bool>,
    pub(super) filter: Signal<bool>,
    selected: Signal<usize>,
}

#[derive(Clone, Default, PartialEq)]
pub(super) struct Results {
    pub(super) rows: Vec<usize>,
    hits: Vec<(usize, Range<usize>)>,
    invalid: bool,
}

impl Options {
    pub(super) fn new() -> Self {
        Self {
            case: signal(false),
            word: signal(false),
            regex: signal(false),
            filter: signal(true),
            selected: signal(0),
        }
    }

    pub(super) fn matches(self, query: &str, lines: &[SharedString]) -> Results {
        let mut pattern = if self.regex.get() {
            query.to_owned()
        } else {
            regex::escape(query)
        };
        if self.word.get() {
            pattern = format!(r"\b(?:{pattern})\b");
        }
        let Ok(re) = regex::RegexBuilder::new(&pattern)
            .case_insensitive(!self.case.get())
            .build()
        else {
            return Results {
                invalid: true,
                ..Default::default()
            };
        };
        let mut results = Results::default();
        for (i, text) in lines.iter().enumerate() {
            let row = results.rows.len();
            for hit in re.find_iter(text).filter(|m| !m.is_empty()) {
                if results.rows.len() == row {
                    results.rows.push(i);
                }
                results.hits.push((row, hit.range()));
            }
        }
        results
    }
}

#[derive(Clone, Copy)]
pub(super) struct Search {
    c: Controls,
    results: Memo<Option<Results>>,
    count: Memo<usize>,
}

impl Search {
    pub(super) fn new(c: Controls, lines: Memo<Vec<SharedString>>) -> Self {
        let results = computed(move || {
            if !c.find.get() {
                return None;
            }
            c.query.with(|query| {
                (!query.is_empty()).then(|| lines.with(|rows| c.options.matches(query, rows)))
            })
        });
        let count = computed(move || results.with(|r| r.as_ref().map_or(0, |v| v.hits.len())));
        let search = Self { c, results, count };
        effect(move || {
            c.query.with(|_| ());
            c.options.case.get();
            c.options.word.get();
            c.options.regex.get();
            c.options.selected.set(0);
        });
        let target = computed(move || search.current().map(|v| v.0));
        effect(move || {
            if let Some(index) = target.get() {
                after_render(move || {
                    c.log.scroll_to_index(
                        index as u32,
                        nsh_core::geometry::percentage(0.5),
                        px(0.),
                        false,
                    )
                });
            }
        });
        search
    }

    fn current(self) -> Option<(usize, Range<usize>)> {
        self.results.with(|r| {
            let r = r.as_ref()?;
            let (row, range) = r.hits.get(self.index())?;
            Some((
                if self.c.options.filter.get() {
                    *row
                } else {
                    r.rows[*row]
                },
                range.clone(),
            ))
        })
    }

    pub(super) fn highlight(self, row: usize) -> Option<Range<usize>> {
        self.current()
            .filter(|(index, _)| *index == row)
            .map(|(_, range)| range)
    }

    pub(super) fn filtered(self) -> Memo<Option<Vec<usize>>> {
        computed(move || {
            if !self.c.options.filter.get() {
                return None;
            }
            self.results.with(|r| r.as_ref().map(|r| r.rows.clone()))
        })
    }

    fn index(self) -> usize {
        self.c
            .options
            .selected
            .get()
            .min(self.count.get().saturating_sub(1))
    }

    fn advance(self, back: bool) {
        let count = self.count.get_untracked();
        if count > 0 {
            let index = untracked(|| self.index());
            self.c.options.selected.set(if back {
                (index + count - 1) % count
            } else {
                (index + 1) % count
            });
        }
    }

    pub(super) fn bar(self) -> View {
        let c = self.c;
        let editing = signal(false);
        let bar = element_ref();
        bar.on_focus_in(move || editing.set(true));
        bar.on_focus_out(move || editing.set(false));
        let typing = signal(false);
        c.field.on_focus_in(move || typing.set(true));
        c.field.on_focus_out(move || typing.set(false));
        let opts = KeyOptions {
            when: nsh_core::keymap::When::Always,
            over_focused: nsh_core::keymap::OverFocused::Always,
            ..Default::default()
        };
        effect(move || {
            if editing.get() {
                on_key_with("escape", opts, move |_| c.toggle_find());
            }
        });
        effect(move || {
            if typing.get() {
                on_key_with("enter", opts, move |_| self.advance(false));
                on_key_with("shift+enter", opts, move |_| self.advance(true));
            }
        });
        let toggle = move |icon, key, option: Signal<bool>| {
            icon_button(
                icon,
                tr(key),
                move || option.get(),
                move || option.update(|v| *v = !*v),
            )
        };
        let disabled = move || self.count.get() == 0;
        view()
            .flex_row()
            .flex_wrap()
            .element_ref(&bar)
            .items_center()
            .gap_1()
            .p_1()
            .w_full()
            .child(
                text_field()
                    .test_id(&format!("{}-filter-field", c.prefix))
                    .element_ref(&c.field)
                    .auto_focus(true)
                    .flex_1()
                    .min_w(px(90.))
                    .placeholder(crate::i18n::tr_string("console.find"))
                    .value(move || c.query.get())
                    .on_change(move |v: &str| c.query.set(v.to_owned())),
            )
            .child(toggle(
                Lucide::CaseSensitive,
                "vcs.match_case",
                c.options.case,
            ))
            .child(toggle(Lucide::WholeWord, "lookup.word", c.options.word))
            .child(toggle(Lucide::Regex, "lookup.regex", c.options.regex))
            .child(
                text(move || {
                    self.results.with(|r| match r {
                        None => SharedString::default(),
                        Some(r) if r.invalid => tr("console.invalid")(),
                        Some(r) if r.hits.is_empty() => tr("console.zero")(),
                        Some(r) => format!("{}/{}", self.index() + 1, r.hits.len()).into(),
                    })
                })
                .text_size(px(12.))
                .max_w(relative(0.42))
                .truncate()
                .text_color(move || {
                    if disabled() {
                        theme().destructive
                    } else {
                        theme().muted_foreground
                    }
                }),
            )
            .child(
                icon_button(
                    Lucide::ChevronUp,
                    tr("lookup.prev"),
                    || false,
                    move || self.advance(true),
                )
                .disabled(disabled),
            )
            .child(
                icon_button(
                    Lucide::ChevronDown,
                    tr("lookup.next"),
                    || false,
                    move || self.advance(false),
                )
                .disabled(disabled),
            )
            .child(toggle(
                Lucide::ListFilter,
                "console.filter",
                c.options.filter,
            ))
            .child(icon_button(
                Lucide::X,
                tr("tab_menu.close"),
                || false,
                move || c.toggle_find(),
            ))
    }
}
