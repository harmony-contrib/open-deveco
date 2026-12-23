//! Member and surround choosers consume only the semantic choices for the
//! captured buffer. Selection changes never write to the editor.
use super::*;
use crate::controls::{button, item_background, item_color, lucide_icon, popup_key};
use open_deveco_core::source::{ArkAction, RefactorOption};
use std::collections::BTreeSet;

pub(super) fn choosing() -> bool {
    source::draft().with(|d| {
        matches!(
            d.action,
            Some(ArkAction::Override | ArkAction::Surround | ArkAction::WrapWith)
        ) && !d.choices.is_empty()
            && d.preview.is_none()
    })
}

pub(super) fn chooser() -> AnyElement {
    let choices = source::draft().with_untracked(|d| d.choices.clone());
    if matches!(
        source::draft().with_untracked(|d| d.action),
        Some(ArkAction::Surround | ArkAction::WrapWith)
    ) {
        surround(choices).into_element()
    } else {
        members(choices).into_element()
    }
}

fn surround(choices: Vec<RefactorOption>) -> impl IntoElement {
    let mut list = view().flex_col().w_full().gap_1();
    let mut buttons = Vec::new();
    for (i, opt) in choices.into_iter().enumerate() {
        let field = element_ref();
        buttons.push(field);
        let label = match opt.key.as_str() {
            "region" | "fold" => format!("{} {}", opt.label, tr("refactor_tools.comments")()),
            _ => opt.label,
        };
        let choose = move || {
            source::edit(opt.key.clone());
            source::submit();
        };
        let key = (i + 1).to_string();
        if i < 9 {
            popup_key(&key, choose.clone());
        }
        list = list.child(
            button()
                .test_id(&format!("surround.{i}"))
                .element_ref(&field)
                .w_full()
                .h(px(24.))
                .px_2()
                .flex_row()
                .items_center()
                .justify_start()
                .gap_2()
                .focus(|s| s.bg(|| theme().accent))
                .hover(|s| s.bg(|| theme().accent))
                .child(
                    text(key)
                        .text_size(px(12.))
                        .w(px(20.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(text(label).text_size(px(13.)).truncate())
                .on_press(choose),
        );
    }
    if let Some(first) = buttons.first().copied() {
        crate::projects::after_render(move || first.focus());
    }
    crate::controls::popup_list_keys(buttons);
    scroll().max_h(px(390.)).w_full().child(list)
}

#[derive(Clone, PartialEq, Eq)]
struct Filters {
    sort: bool,
    grouped: bool,
    methods: bool,
    fields: bool,
    folded: BTreeSet<String>,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            sort: false,
            grouped: true,
            methods: true,
            fields: true,
            folded: BTreeSet::new(),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Selection {
    cursor: Option<usize>,
    anchor: Option<usize>,
    rows: BTreeSet<usize>,
}
impl Selection {
    fn single(i: Option<usize>) -> Self {
        Self {
            cursor: i,
            anchor: i,
            rows: i.into_iter().collect(),
        }
    }
    fn select(&mut self, next: usize, visible: &[usize], extend: bool, toggle: bool) {
        self.cursor = Some(next);
        if extend
            && let Some(start) = visible.iter().position(|i| Some(*i) == self.anchor)
            && let Some(end) = visible.iter().position(|i| *i == next)
        {
            self.rows = visible[start.min(end)..=start.max(end)]
                .iter()
                .copied()
                .collect();
        } else if toggle {
            if !self.rows.insert(next) {
                self.rows.remove(&next);
            }
            self.anchor = Some(next);
        } else {
            *self = Self::single(Some(next));
        }
    }
}

#[derive(Clone, Copy)]
struct MemberList {
    choices: Signal<Vec<RefactorOption>>,
    selection: Signal<Selection>,
    filters: Signal<Filters>,
    host: ElementRef,
}

impl MemberList {
    fn order(self, hide_folded: bool) -> Vec<usize> {
        let f = self.filters.get();
        self.choices.with_untracked(|items| {
            let mut order: Vec<_> = items
                .iter()
                .enumerate()
                .filter_map(|(i, opt)| {
                    let enabled = if opt.field { f.fields } else { f.methods };
                    (enabled && !(hide_folded && f.grouped && f.folded.contains(&opt.group)))
                        .then_some(i)
                })
                .collect();
            if f.sort {
                order.sort_by_key(|&i| {
                    let opt = &items[i];
                    (
                        if f.grouped {
                            opt.group.clone()
                        } else {
                            String::new()
                        },
                        opt.label.to_lowercase(),
                    )
                });
            }
            order
        })
    }
    fn sync(self) {
        let ids = self.selection.with_untracked(|s| {
            self.choices.with_untracked(|items| {
                s.rows
                    .iter()
                    .map(|&i| items[i].key.as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
        });
        source::edit(ids);
        self.host.focus();
    }
    fn filter(self, update: impl FnOnce(&mut Filters)) {
        self.filters.update(update);
        let order = self.order(true);
        self.selection.update(|sel| {
            sel.rows.retain(|i| order.contains(i));
            if sel.cursor.is_none_or(|i| !order.contains(&i)) {
                *sel =
                    Selection::single(sel.rows.first().copied().or_else(|| order.first().copied()));
            }
        });
        self.sync();
    }
    fn pick(self, i: usize, extend: bool, toggle: bool) {
        let order = self.order(true);
        self.selection
            .update(|sel| sel.select(i, &order, extend, toggle));
        self.sync();
    }
    fn bind(self) {
        for (key, down, extend) in [
            ("up", false, false),
            ("down", true, false),
            ("shift+up", false, true),
            ("shift+down", true, true),
        ] {
            popup_key(key, move || {
                let order = self.order(true);
                let current = self.selection.with_untracked(|s| s.cursor);
                let pos = order.iter().position(|i| Some(*i) == current).unwrap_or(0);
                let to = if down { pos + 1 } else { pos.saturating_sub(1) };
                if let Some(&i) = order.get(to) {
                    self.pick(i, extend, false);
                }
            });
        }
        for (key, last) in [("home", false), ("end", true)] {
            popup_key(key, move || {
                let order = self.order(true);
                if let Some(&i) = if last { order.last() } else { order.first() } {
                    self.pick(i, false, false);
                }
            });
        }
        popup_key("space", move || {
            if let Some(i) = self.selection.with_untracked(|s| s.cursor) {
                self.pick(i, false, true);
            }
        });
        popup_key(
            if cfg!(target_os = "macos") {
                "cmd+a"
            } else {
                "ctrl+a"
            },
            move || {
                let rows = self.order(true);
                self.selection
                    .update(|sel| sel.rows = rows.into_iter().collect());
                self.sync();
            },
        );
        popup_key("enter", source::submit);
    }

    fn toolbar(self) -> View {
        row()
            .child(
                icon_button(
                    Lucide::ArrowDownAZ,
                    tr("refactor_tools.sort"),
                    move || self.filters.with(|s| s.sort),
                    move || self.filter(|s| s.sort = !s.sort),
                )
                .test_id("override.sort"),
            )
            .child(
                icon_button(
                    Lucide::Box,
                    tr("refactor_tools.classes"),
                    move || self.filters.with(|s| s.grouped),
                    move || self.filter(|s| s.grouped = !s.grouped),
                )
                .test_id("override.classes"),
            )
            .child(
                icon_button(
                    Lucide::SquareFunction,
                    tr("refactor_tools.methods"),
                    move || self.filters.with(|s| s.methods),
                    move || self.filter(|s| s.methods = !s.methods),
                )
                .test_id("override.methods"),
            )
            .child(
                icon_button(
                    Lucide::Braces,
                    tr("refactor_tools.fields"),
                    move || self.filters.with(|s| s.fields),
                    move || self.filter(|s| s.fields = !s.fields),
                )
                .test_id("override.fields"),
            )
            .child(
                icon_button(
                    Lucide::ChevronsUpDown,
                    tr("refactor_tools.expand"),
                    || false,
                    move || self.filter(|s| s.folded.clear()),
                )
                .disabled(move || !self.filters.with(|s| s.grouped))
                .test_id("override.expand"),
            )
            .child(
                icon_button(
                    Lucide::ChevronsDownUp,
                    tr("refactor_tools.collapse"),
                    || false,
                    move || {
                        self.filter(|s| {
                            s.folded = self.choices.with_untracked(|items| {
                                items.iter().map(|i| i.group.clone()).collect()
                            })
                        })
                    },
                )
                .disabled(move || !self.filters.with(|s| s.grouped))
                .test_id("override.collapse"),
            )
    }

    fn header(self, group: String, folded: bool) -> impl IntoElement {
        button()
            .test_id(&format!("override.group.{group}"))
            .flex_row()
            .flex_shrink_0()
            .w_full()
            .px_1()
            .h(px(20.))
            .justify_start()
            .items_center()
            .gap_1()
            .child(lucide_icon(
                if folded {
                    Lucide::ChevronRight
                } else {
                    Lucide::ChevronDown
                },
                14.,
                || color(theme().muted_foreground),
            ))
            .child(lucide_icon(Lucide::Box, 15., || color(theme().foreground)))
            .child(
                text(group.clone())
                    .test_id(&format!("override.label.{group}"))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .on_press(move || {
                self.filter(|s| {
                    if !s.folded.insert(group.clone()) {
                        s.folded.remove(&group);
                    }
                })
            })
    }

    fn member(self, i: usize, item: &RefactorOption) -> impl IntoElement {
        let anchor = element_ref();
        let active = move || self.selection.with(|s| s.rows.contains(&i));
        effect(move || {
            if self.selection.with(|s| s.cursor == Some(i)) {
                anchor.reveal(Default::default());
            }
        });
        row()
            .h(px(20.))
            .flex_shrink_0()
            .px_2()
            .element_ref(&anchor)
            .role(AccessibilityRole::TreeItem)
            .test_id(&format!("override.row.{i}"))
            .label(SharedString::from(item.label.clone()))
            .accessibility_state(move || AccessibilityState {
                selected: active(),
                ..Default::default()
            })
            .bg(move || item_background(active(), false))
            .hover(|s| s.bg(move || item_background(active(), true)))
            .child(view().w(px(12.)))
            .child(lucide_icon(
                if item.field {
                    Lucide::Braces
                } else {
                    Lucide::SquareFunction
                },
                14.,
                move || {
                    color(if active() {
                        item_color(true)
                    } else {
                        crate::icons::Tone::Error.color()
                    })
                },
            ))
            .child(lucide_icon(Lucide::LockOpen, 11., move || {
                color(if active() {
                    item_color(true)
                } else {
                    crate::icons::Tone::Success.color()
                })
            }))
            .child(
                text(item.label.clone())
                    .text_size(px(13.))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_color(move || {
                        if active() {
                            item_color(true)
                        } else {
                            theme().foreground
                        }
                    }),
            )
            .on_press(move |e: &PressEvent| {
                self.pick(i, e.modifiers.shift, e.modifiers.cmd || e.modifiers.ctrl);
                if e.clicks > 1 {
                    source::submit();
                }
            })
    }

    fn rows(self) -> View {
        let filters = self.filters.get();
        let order = self.order(false);
        let mut rows = view().w_full().flex_col().py_1();
        if order.is_empty() {
            return rows
                .child(text(tr("source.nothing_here")).text_color(|| theme().muted_foreground));
        }
        self.choices.with_untracked(|items| {
            let mut previous = None;
            for i in order {
                let item = &items[i];
                if filters.grouped {
                    let folded = filters.folded.contains(&item.group);
                    if previous != Some(&item.group) {
                        previous = Some(&item.group);
                        rows = rows.child(self.header(item.group.clone(), folded));
                    }
                    if folded {
                        continue;
                    }
                }
                rows = rows.child(self.member(i, item));
            }
            rows
        })
    }
}

fn members(choices: Vec<RefactorOption>) -> impl IntoElement {
    let host = element_ref();
    let selected = source::draft().with_untracked(|d| d.parameter.clone());
    let mut sel = Selection::single(None);
    sel.rows = choices
        .iter()
        .enumerate()
        .filter_map(|(i, item)| selected.lines().any(|s| s == item.key).then_some(i))
        .collect();
    sel.cursor = sel.rows.first().copied();
    sel.anchor = sel.cursor;
    let list = MemberList {
        choices: signal(choices),
        selection: signal(sel),
        filters: signal(Filters::default()),
        host,
    };
    list.bind();
    crate::projects::after_render(move || host.focus());
    view()
        .w_full()
        .h(px(423.))
        .min_h(px(0.))
        .flex_col()
        .element_ref(&host)
        .focusable(true)
        .child(list.toolbar().flex_shrink_0())
        .child(
            scroll()
                .w_full()
                .horizontal()
                .flex_1()
                .min_h(px(0.))
                .border_1()
                .border_color(|| theme().border)
                .child(
                    scroll()
                        .h_full()
                        .min_w(relative(1.))
                        .child(dynamic(move || list.rows())),
                ),
        )
}
