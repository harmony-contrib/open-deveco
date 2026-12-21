use super::model::{self, Results, Tab, options, tab};
use super::*;
use crate::controls::{hint_tooltip, lucide_icon, menu_action_row};

fn switch(next: Tab) {
    if tab() != next {
        todo::close_editor();
        options().update(|s| s.tab = next);
    }
}

fn tabs() -> impl IntoElement {
    let mut choices = view().flex_row().items_center().h(px(30.)).flex_shrink_0();
    let order = [
        (Tab::Project, "todo.project"),
        (Tab::Current, "todo.current"),
        (Tab::Scoped, "todo.scope"),
        (Tab::Changes, "todo.changelist"),
    ];
    let anchors = order.map(|_| element_ref());
    for (idx, (target, id)) in order.into_iter().enumerate() {
        let active = move || tab() == target;
        let anchor = anchors[idx];
        let focused = signal(false);
        anchor.on_focus_in(move || {
            focused.set(true);
            anchor.reveal(Default::default());
        });
        anchor.on_focus_out(move || focused.set(false));
        effect(move || {
            if !focused.get() {
                return;
            }
            for (key, to) in [
                ("left", (idx + order.len() - 1) % order.len()),
                ("right", (idx + 1) % order.len()),
            ] {
                nsh_core::element::on_key_with(
                    key,
                    nsh_core::element::KeyOptions {
                        for_focus: true,
                        ..Default::default()
                    },
                    move |_| {
                        anchors[to].focus();
                        switch(order[to].0);
                    },
                );
            }
        });
        choices = choices.child(
            button()
                .element_ref(&anchor)
                .test_id(id)
                .selected(active)
                .h_full()
                .px_2()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .border_b(px(2.))
                .border_color(move || {
                    if active() {
                        theme().ring
                    } else {
                        AdaptiveColor::TRANSPARENT
                    }
                })
                .hover(|s| s.bg(|| theme().sidebar_accent))
                .focus_visible(|s| s.outline(px(1.)).outline_color(|| theme().ring))
                .on_press(move || {
                    anchor.focus();
                    switch(target)
                })
                .child(
                    text(move || target.label())
                        .text_size(px(12.5))
                        .text_color(|| theme().sidebar_foreground),
                ),
        );
    }
    scroll()
        .horizontal()
        .test_id("todo.tabs")
        .flex_1()
        .min_w(px(0.))
        .h(px(31.))
        .child(choices)
}

fn filter() -> impl IntoElement {
    text_field()
        .test_id("todo.filter")
        .min_w(px(60.))
        .max_w(px(200.))
        .flex_1()
        .placeholder(tr_string("todo.filter"))
        .value(|| draft().with(|s| s.filter.clone()))
        .on_change(|v: &str| draft().update(|s| s.filter = v.to_owned()))
}

fn title_options() -> View {
    let menu = icon_menu(Lucide::EllipsisVertical, "todo_tools.options", 26.)
        .child(menu_action(tr("todo.edit_filters"), edit_filters))
        .child(
            menu_action(tr("todo_tools.project_rules"), open_project_rules)
                .disabled(|| index().with(|s| s.rules.is_some() || s.patterns.is_none())),
        )
        .child(icon_menu_check_action(
            || options().with(|o| !o.hide_preview),
            tr("todo_tools.preview"),
            preview,
        ))
        .child(icon_menu_check_action(
            || options().with(|o| o.single_click),
            tr("todo_tools.navigate"),
            single_click,
        ));
    view()
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .child(
            icon_button(
                Lucide::RefreshCw,
                tr("explorer.refresh"),
                || false,
                todo::refresh_all,
            )
            .test_id("todo.refresh")
            .tooltip(hint_tooltip(tr("explorer.refresh"))),
        )
        .child(menu)
        .child(crate::panels::hide_tool())
}

pub(super) fn title(narrow: Signal<bool>) -> View {
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .flex_shrink_0()
        .bg(|| theme().sidebar)
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            crate::panels::tool_header()
                .gap_1()
                .child(crate::panels::panel_title(store::BottomTab::Todo))
                .child(when(move || !narrow.get(), tabs))
                .child(filter())
                .child(title_options()),
        )
        .child(when(
            move || narrow.get(),
            || view().w_full().h(px(31.)).flex_row().child(tabs()),
        ))
        .child(when(
            || tab() == Tab::Scoped,
            || {
                view()
                    .test_id("todo.scope-picker")
                    .h(px(32.))
                    .w_full()
                    .px_2()
                    .justify_center()
                    .child(crate::panels::search::scope_selector(
                        || options().with(|s| s.scope.clone()),
                        |scope| {
                            options().update(|s| s.scope = scope);
                            model::select(model::Key::Root);
                        },
                    ))
            },
        ))
}

fn single_click() {
    options().update(|o| o.single_click = !o.single_click)
}
fn preview() {
    options().update(|o| o.hide_preview = !o.hide_preview)
}

#[derive(Clone, Copy)]
pub(super) enum Group {
    Modules,
    Packages,
    Flatten,
}
impl Group {
    fn active(self) -> bool {
        options().with(|s| match self {
            Self::Modules => s.grouping.modules,
            Self::Packages => s.grouping.packages,
            Self::Flatten => s.grouping.flatten,
        })
    }
    fn enabled(self) -> bool {
        tab() != Tab::Current && (!matches!(self, Self::Flatten) || Self::Packages.active())
    }
    pub(super) fn toggle(self) {
        if !self.enabled() {
            return;
        }
        options().update(|s| {
            let value = match self {
                Self::Modules => &mut s.grouping.modules,
                Self::Packages => &mut s.grouping.packages,
                Self::Flatten => &mut s.grouping.flatten,
            };
            *value = !*value;
        });
    }
    fn item(self, key: &'static str, shortcut: &'static str) -> impl IntoElement {
        let mark = when(
            move || self.active(),
            || lucide_icon(Lucide::Check, 13., || color(theme().ring)),
        );
        menu_action_row(
            mark,
            tr(key),
            SharedString::from(key_label(shortcut)),
            move || self.toggle(),
        )
        .disabled(move || !self.enabled())
    }
}
fn grouping() -> impl IntoElement {
    icon_menu(Lucide::ListTree, "todo_tools.group", 26.)
        .child(Group::Modules.item("todo_tools.modules", "ctrl+m"))
        .child(Group::Packages.item("todo_tools.packages", "ctrl+p"))
        .child(Group::Flatten.item("todo_tools.flatten", "ctrl+f"))
}

fn occurrence(tree: Results, forward: bool) -> impl IntoElement {
    let (icon, key, id) = if forward {
        (Lucide::ArrowDown, "todo_tools.next", "todo.next")
    } else {
        (Lucide::ArrowUp, "todo_tools.previous", "todo.previous")
    };
    let target = computed(move || tree.get().neighbor(&model::selected(), forward));
    icon_button(
        icon,
        tr(key),
        || false,
        move || {
            if let Some(i) = target.get() {
                let result = tree.get();
                result.reveal(i);
                if let Some(hit) = result.nodes[i].hit {
                    todo::navigate(&result.items[hit]);
                }
            }
        },
    )
    .test_id(id)
    .disabled(move || target.get().is_none())
    .tooltip(hint_tooltip(tr(key)))
}

pub(super) fn actions(tree: Results) -> impl IntoElement {
    scroll()
        .w(px(34.))
        .h_full()
        .min_h(px(0.))
        .flex_shrink_0()
        .border_r_1()
        .border_color(|| theme().border)
        .child(
            view()
                .w_full()
                .flex_shrink_0()
                .flex_col()
                .items_center()
                .py_1()
                .child(occurrence(tree, false))
                .child(occurrence(tree, true))
                .child(view().test_id("todo.patterns").child(filters()))
                .child(
                    icon_button(
                        Lucide::Crosshair,
                        tr("todo_tools.navigate"),
                        || options().with(|o| o.single_click),
                        single_click,
                    )
                    .test_id("todo.autoscroll")
                    .tooltip(hint_tooltip(tr("todo_tools.navigate"))),
                )
                .child(
                    icon_button(
                        Lucide::ChevronsUpDown,
                        tr("explorer.expand_all"),
                        || false,
                        move || model::fold_all(&tree.get(), false),
                    )
                    .test_id("todo.expand")
                    .tooltip(hint_tooltip(tr("explorer.expand_all"))),
                )
                .child(
                    icon_button(
                        Lucide::ChevronsDownUp,
                        tr("explorer.collapse_all"),
                        || false,
                        move || model::fold_all(&tree.get(), true),
                    )
                    .test_id("todo.collapse")
                    .tooltip(hint_tooltip(tr("explorer.collapse_all"))),
                )
                .child(when(|| tab() != Tab::Current, grouping))
                .child(
                    icon_button(
                        Lucide::Columns2,
                        tr("todo_tools.preview"),
                        || options().with(|o| !o.hide_preview),
                        preview,
                    )
                    .test_id("todo.preview-toggle")
                    .tooltip(hint_tooltip(tr("todo_tools.preview"))),
                ),
        )
}
