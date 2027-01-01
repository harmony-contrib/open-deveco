//! A tab belongs to a physical editor group. A drop targets the group
//! under the pointer, regardless of which editor last had keyboard focus.
use crate::{
    controls::{self, hint_tooltip, with_context_menu},
    i18n::tr,
    icons::Lucide,
    plugins::{self, Target},
    store::{self, GroupId, SplitDirection},
};
use nsh_base::theme;
use nsh_core::{LineHeight, prelude::*};
use open_deveco_core::{
    model::{CloseButtonPosition, TabsLayout},
    plugin::ChangeKind,
};

#[derive(Clone, Copy)]
struct Tab {
    index: usize,
    group: GroupId,
}

impl Tab {
    fn activate(self) {
        store::focus_group(self.group);
        super::activate_file(self.index);
    }

    fn close(self) {
        store::focus_group(self.group);
        store::close_tab(self.index);
    }

    fn drop_at(self, event: &DragEvent) {
        if let Some(id) = super::compare::dragging(&event.value) {
            super::compare::drop_on_group(id, self.group.legacy_split());
            return;
        }
        let Some(&source) = event.value.downcast_ref::<Tab>() else {
            return;
        };
        if self.index == source.index && self.group == source.group {
            return;
        }
        let before = if event.position.x < event.size.width * 0.5 {
            Some(self.index)
        } else {
            let tabs = store::group_tabs(self.group);
            let Some(pos) = tabs.iter().position(|&i| i == self.index) else {
                return;
            };
            tabs.get(pos + 1).copied()
        };
        if self.group != source.group || before != Some(source.index) {
            store::move_tab(source.index, source.group, self.group, before);
        }
    }
}

pub(crate) fn accepts_tab(value: &DragValue) -> bool {
    value.downcast_ref::<Tab>().is_some()
}

fn accepts(value: &DragValue) -> bool {
    value.downcast_ref::<Tab>().is_some() || super::compare::dragging(value).is_some()
}

/// Dropping a tab outside any tab strip or split target detaches it into its
/// own floating editor window.
pub(crate) fn detach_drop(event: &DragEvent) {
    if let Some(tab) = event.value.downcast_ref::<Tab>() {
        store::detach_tab(tab.index, tab.group);
    }
}

fn tab_id(group: GroupId, name: &str) -> String {
    format!("{}{name}", group.prefix())
}

fn unsaved_dot(group: GroupId) -> impl IntoElement {
    view()
        .test_id(&tab_id(group, "tab-unsaved"))
        .accessible(true)
        .label(tr("editor.unsaved"))
        .w(move || px(crate::theme::display::editor_tab_dirty_size()))
        .h(move || px(crate::theme::display::editor_tab_dirty_size()))
        .flex_shrink_0()
        .rounded_full()
        .bg(|| theme().ring)
}

fn close_button(
    tab: Tab,
    title: Memo<SharedString>,
    active: Memo<bool>,
    marked: Memo<bool>,
    hovered: Signal<bool>,
) -> impl IntoElement {
    let dot = move || marked.get() && !hovered.get();
    nsh_base::button()
        .test_id(&tab_id(tab.group, &format!("close-tab-{}", tab.index)))
        .accessibility_label(move || {
            SharedString::from(format!("{} {}", tr("editor.close_tab")(), title.get()))
        })
        .tooltip(controls::hint_tooltip_with_shortcut("editor.close_tab"))
        .style_when(
            move || !active.get() && !hovered.get() && !marked.get(),
            |s| s.opacity(0.),
        )
        .on_press(move || tab.close())
        .w(move || px(crate::theme::display::editor_tab_close_size()))
        .h(move || px(crate::theme::display::editor_tab_close_size()))
        .flex_shrink_0()
        .focus_visible(|s| s.opacity(1.).outline(px(2.)).outline_color(|| theme().ring))
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .hover(|s| s.bg(|| theme().secondary))
        .child(when(dot, move || unsaved_dot(tab.group)))
        .child(when(
            move || !dot(),
            || {
                controls::reactive_lucide_icon(
                    Lucide::X,
                    crate::theme::display::editor_tab_close_icon_size,
                    || color(theme().muted_foreground),
                )
            },
        ))
}

/// Reserve the close-button slot when the button is hidden so dirty
/// indicators and title bounds stay stable across edits and preference changes.
/// The slot stays reserved even while the modified marker is hidden.
fn hidden_close_status(group: GroupId, marked: Memo<bool>) -> impl IntoElement {
    view()
        .w(move || px(crate::theme::display::editor_tab_close_size()))
        .h(move || px(crate::theme::display::editor_tab_close_size()))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .child(when(move || marked.get(), move || unsaved_dot(group)))
}

fn tab_title_limit(layout: TabsLayout, room: f32, count: usize, vertical: bool) -> f32 {
    let overhead = crate::theme::display::editor_tab_title_overhead();
    let label = match layout {
        TabsLayout::Scroll => {
            if vertical {
                128.
            } else {
                280.
            }
        }
        TabsLayout::Squeeze => room / count.max(1) as f32 - overhead,
        TabsLayout::MultipleRows => room - overhead,
    };
    label.clamp(24., 280.)
}

fn pinned_row_id(group: GroupId) -> String {
    match group.index() {
        0 => "editor-pinned-tabs".to_owned(),
        1 => "split-editor-pinned-tabs".to_owned(),
        other => format!("pane{other}-editor-pinned-tabs"),
    }
}

fn group_has_overlay_tabs(group: GroupId) -> bool {
    let split = group.legacy_split();
    plugins::vcs::diff_tabs::has_tabs(split)
        || crate::windows::resources::string_tabs::has_tabs(split)
        || super::compare::has_tabs(split)
}

fn tab_list(
    group: GroupId,
    indices: Memo<Vec<usize>>,
    overlays: bool,
    max_title: Memo<f32>,
    vertical: bool,
    multiline: bool,
    height: Signal<f32>,
) -> impl IntoElement {
    view()
        .role(AccessibilityRole::Tablist)
        .flex_row()
        .items_center()
        .when(multiline, |v| {
            v.flex_wrap()
                .w_full()
                .on_layout(move |b: &Bounds<Points>| height.set(b.size.height.0))
        })
        .when(vertical, |v| v.flex_col().items_start().w_full())
        .child(each(
            move || indices.get(),
            |idx| *idx,
            move |item, _| {
                tab_item(
                    Tab {
                        index: item.get_untracked(),
                        group,
                    },
                    max_title,
                    vertical,
                )
            },
        ))
        .when(overlays, |v| {
            v.child(plugins::vcs::diff_tabs::strip(group.legacy_split()))
                .child(crate::windows::resources::string_tabs::strip(
                    group.legacy_split(),
                ))
                .child(super::compare::strip(group.legacy_split()))
        })
}

fn tab_item(tab: Tab, max_title: Memo<f32>, vertical: bool) -> impl IntoElement {
    let Tab { index, group } = tab;
    let active =
        computed(move || !super::covered(group) && store::pane_file_index(group) == Some(index));
    let hovered = signal(false);
    let drop_before = signal(None::<bool>);
    let anchor = element_ref();
    effect(move || {
        if active.get() {
            anchor.reveal(Default::default());
        }
    });
    let dirty = computed(move || store::is_tab_dirty(index));
    let mark_modified =
        computed(move || store::editor_pref(|p| p.editor_options.editor_tabs.mark_modified));
    let marked = computed(move || dirty.get() && mark_modified.get());
    let title = computed(move || store::tab_title(index));
    let language = computed(move || store::tab_language(index));
    let close_position = computed(move || {
        store::editor_pref(|p| p.editor_options.editor_tabs.close_button_position)
    });
    let file_icon = when(
        || store::editor_pref(|p| p.editor_options.editor_tabs.icons),
        move || {
            view()
                .test_id(&tab_id(group, &format!("tab-icon-{index}")))
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .child(dynamic(move || {
                    plugins::file_icon_sized(
                        move || store::tab_label(index),
                        language.get(),
                        None,
                        crate::theme::display::editor_tab_icon_size(),
                    )
                }))
        },
    );
    let item = view()
        .element_ref(&anchor)
        .on_mouse_enter(move |_: &nsh_core::MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &nsh_core::MouseEvent| hovered.set(false))
        .on_mouse_up(move |e: &nsh_core::MouseEvent| match e.button {
            Some(nsh_core::MouseButton::Middle) => tab.close(),
            Some(nsh_core::MouseButton::Right) => store::focus_group(group),
            _ => {}
        })
        .can_drop(accepts)
        .on_drag_over(move |e: &DragEvent| drop_before.set(Some(e.position.x < e.size.width * 0.5)))
        .on_drag_leave(move |_: &DragEvent| drop_before.set(None))
        .on_drop(move |event: &DragEvent| {
            drop_before.set(None);
            tab.drop_at(event);
        })
        .relative()
        .when(vertical, |v| v.w_full().pr_2())
        .h(move || px(crate::theme::display::editor_tab_height()))
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .pr_1p5()
        .bg(move || {
            if active.get() {
                theme().background
            } else {
                theme().sidebar
            }
        })
        .hover(|s| {
            s.bg(move || {
                if active.get() {
                    theme().background
                } else {
                    theme().accent
                }
            })
        })
        .child(when(
            move || close_position.get() == CloseButtonPosition::Left,
            move || {
                view()
                    .pl_1p5()
                    .flex_shrink_0()
                    .child(close_button(tab, title, active, marked, hovered))
            },
        ))
        .child(
            view()
                .test_id(&tab_id(group, &format!("editor-tab-{index}")))
                .role(AccessibilityRole::Tab)
                .accessible(true)
                .label(move || title.get())
                .optional_accessibility_description(move || {
                    (dirty.get() && !mark_modified.get()).then(|| tr("editor.unsaved")())
                })
                .focusable(true)
                .accessibility_state(move || AccessibilityState {
                    selected: active.get(),
                    ..Default::default()
                })
                .tooltip(hint_tooltip(move || {
                    if store::editor_pref(|p| p.editor_options.editor_tabs.full_path) {
                        store::tab_path(index)
                    } else {
                        title.get()
                    }
                }))
                .on_press(move |e: &PressEvent| {
                    if e.clicks == 2 {
                        store::keep_tab(group, index);
                    }
                    tab.activate();
                })
                .drag_value(DragValue::new(tab))
                .drag_preview(
                    view()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(|| theme().popover)
                        .border_1()
                        .border_color(|| theme().border)
                        .shadow_md()
                        .child(
                            text(move || title.get())
                                .text_size(move || {
                                    px(crate::theme::display::editor_tab_label_size())
                                })
                                .text_color(|| theme().popover_foreground),
                        ),
                )
                .h_full()
                .flex_row()
                .gap(move || px(crate::theme::display::editor_tab_gap()))
                .pl(move || px(crate::theme::display::editor_tab_padding_left()))
                .pr(move || px(crate::theme::display::editor_tab_padding_right()))
                .when(group.index() > 1, |v| {
                    v.child(
                        text(group.label())
                            .text_size(px(10.))
                            .text_color(|| theme().muted_foreground)
                            .flex_shrink_0(),
                    )
                })
                .child(when(
                    move || store::is_tab_pinned(index),
                    || {
                        controls::reactive_lucide_icon(
                            Lucide::Pin,
                            crate::theme::display::editor_tab_pin_size,
                            || color(theme().ring),
                        )
                    },
                ))
                .child(file_icon)
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .items_center()
                .justify_center()
                .child(
                    text(move || title.get())
                        .test_id(&tab_id(group, &format!("tab-title-{index}")))
                        .style_when(move || store::preview_tab(group, index), |s| s.italic())
                        .style_when(
                            move || store::tab_has_error(index),
                            |s| {
                                s.underline()
                                    .text_decoration_wavy()
                                    .text_decoration_color(|| theme().destructive)
                            },
                        )
                        .max_w(move || px(max_title.get()))
                        .truncate()
                        .text_size(move || px(crate::theme::display::editor_tab_label_size()))
                        .line_height(LineHeight::Normal)
                        .text_color(move || match store::tab_git_status(index) {
                            Some(ChangeKind::Ignored) => theme().muted_foreground,
                            Some(kind) => crate::plugins::vcs::change_color(kind),
                            None if active.get() => theme().foreground,
                            None => theme().muted_foreground,
                        }),
                ),
        )
        .child(when(
            move || close_position.get() == CloseButtonPosition::Right,
            move || close_button(tab, title, active, marked, hovered),
        ))
        .child(when(
            move || close_position.get() == CloseButtonPosition::None,
            move || hidden_close_status(group, marked),
        ))
        .child(when(
            move || active.get(),
            || {
                view()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(3.))
                    .bg(|| theme().ring)
            },
        ))
        .child(when(
            move || drop_before.get().is_some(),
            move || {
                view()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(px(2.))
                    .bg(|| theme().ring)
                    .style_when(move || drop_before.get() == Some(true), |s| s.left_0())
                    .style_when(move || drop_before.get() == Some(false), |s| s.right_0())
            },
        ));
    let mut items = super::tab_menu::tab_context_menu_items(index, group);
    items.push(plugins::menu_items("editorTab.context", Target::Tab(index)));
    with_context_menu(item, items)
}

fn split_button(
    group: GroupId,
    icon: Lucide,
    key: &'static str,
    direction: SplitDirection,
) -> impl IntoElement {
    let over = signal(false);
    let test_id = match group.index() {
        0 => key.to_owned(),
        _ => format!("{}{key}", group.prefix()),
    };
    view()
        .test_id(&test_id)
        .can_drop(accepts)
        .on_drag_enter(move |_: &DragEvent| over.set(true))
        .on_drag_leave(move |_: &DragEvent| over.set(false))
        .on_drop(move |e: &DragEvent| {
            over.set(false);
            if let Some(id) = super::compare::dragging(&e.value) {
                super::compare::drop_on_split(id, direction);
                return;
            }
            let Some(source) = e.value.downcast_ref::<Tab>().copied() else {
                return;
            };
            if source.group == group && store::group_tabs(group).len() > 1 {
                store::split_and_move_tab(source.index, group, direction);
            } else if source.group != group {
                if let Some(created) = store::split_tab_in(source.index, group, direction, false) {
                    store::move_tab(source.index, source.group, created, None);
                }
            } else {
                store::split_tab_in(source.index, group, direction, false);
            }
        })
        .child(
            controls::command_button(
                icon,
                key,
                move || over.get() || store::split_mode() == Some(direction),
                move || {
                    if super::compare::visible(group.legacy_split()) || super::compare::focused() {
                        super::compare::split_active(direction);
                    } else if let Some(index) = store::pane_file_index(group) {
                        store::focus_group(group);
                        store::split_tab(index, direction);
                    }
                },
            )
            .test_id(&format!("{test_id}.action")),
        )
}

pub(super) fn tab_bar(group: impl Into<GroupId>) -> impl IntoElement {
    tab_bar_inner(group.into(), false, false)
}

/// Vertical tab strip for the Left/Right tab-position settings.
pub(super) fn tab_bar_side(group: impl Into<GroupId>, right: bool) -> impl IntoElement {
    tab_bar_inner(group.into(), true, right)
}

fn tab_bar_inner(group: GroupId, vertical: bool, right: bool) -> impl IntoElement {
    let tabs = computed(move || store::group_tabs(group));
    let separated = computed(move || {
        !vertical && store::editor_pref(|p| p.editor_options.editor_tabs.pinned_row_enabled())
    });
    let pinned_tabs = computed(move || {
        if !separated.get() {
            return Vec::new();
        }
        tabs.get()
            .into_iter()
            .filter(|&index| store::is_tab_pinned(index))
            .collect::<Vec<_>>()
    });
    let unpinned_tabs = computed(move || {
        if !separated.get() {
            return tabs.get();
        }
        tabs.get()
            .into_iter()
            .filter(|&index| !store::is_tab_pinned(index))
            .collect::<Vec<_>>()
    });
    let pinned_row_active =
        computed(move || separated.get() && pinned_tabs.with(|pinned| !pinned.is_empty()));
    let regular_row_active = computed(move || {
        pinned_row_active.get()
            && (unpinned_tabs.with(|unpinned| !unpinned.is_empty())
                || group_has_overlay_tabs(group))
    });
    let regular_tabs = computed(move || {
        if pinned_row_active.get() {
            unpinned_tabs.get()
        } else {
            tabs.get()
        }
    });
    let layout = computed(move || {
        let layout = store::editor_pref(|p| p.editor_options.editor_tabs.effective_layout());
        if vertical { TabsLayout::Scroll } else { layout }
    });
    let room = signal(0f32);
    let height = signal(40f32);
    let regular_max_title = computed(move || {
        tab_title_limit(
            layout.get(),
            room.get(),
            regular_tabs.with(Vec::len),
            vertical,
        )
    });
    let pinned_max_title = computed(move || {
        tab_title_limit(
            layout.get(),
            room.get(),
            pinned_tabs.with(Vec::len),
            vertical,
        )
    });
    let bar_height = computed(move || {
        let row = crate::theme::display::editor_tab_bar_height();
        let multiline = layout.get() == TabsLayout::MultipleRows;
        let measured = if multiline {
            height.get().clamp(row, row * 3.0)
        } else {
            row
        };
        if pinned_row_active.get() {
            if regular_row_active.get() {
                row + if multiline { measured } else { row }
            } else {
                row
            }
        } else {
            measured
        }
    });
    let strip = dynamic(move || {
        let multiline = layout.get() == TabsLayout::MultipleRows && !vertical;
        if pinned_row_active.get() {
            let pinned_list = tab_list(
                group,
                pinned_tabs,
                false,
                pinned_max_title,
                false,
                false,
                height,
            );
            let pinned_id = pinned_row_id(group);
            let pinned_row = scroll()
                .test_id(&pinned_id)
                .horizontal()
                .w_full()
                .h(move || px(crate::theme::display::editor_tab_bar_height()))
                .flex_shrink_0()
                .child(pinned_list);
            let regular_row = when(
                move || regular_row_active.get(),
                move || {
                    let list = tab_list(
                        group,
                        regular_tabs,
                        true,
                        regular_max_title,
                        false,
                        multiline,
                        height,
                    );
                    let row = if multiline {
                        scroll()
                    } else {
                        scroll().horizontal()
                    };
                    row.flex_1()
                        .min_w(px(0.))
                        .min_h(px(0.))
                        .w_full()
                        .child(list)
                },
            );
            return view()
                .flex_col()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .on_layout(move |b: &Bounds<Points>| room.set(b.size.width.0))
                .child(pinned_row)
                .child(regular_row)
                .into_element();
        }
        let list = tab_list(
            group,
            regular_tabs,
            true,
            regular_max_title,
            vertical,
            multiline,
            height,
        );
        let strip = if multiline {
            scroll()
        } else if vertical {
            scroll().w_full()
        } else {
            scroll().horizontal()
        };
        strip
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .on_layout(move |b: &Bounds<Points>| room.set(b.size.width.0))
            .child(list)
            .into_element()
    });
    let bar_id = match group.index() {
        0 => "editor-tabs".to_owned(),
        1 => "split-editor-tabs".to_owned(),
        other => format!("pane{other}-editor-tabs"),
    };
    view()
        .test_id(&bar_id)
        .when(vertical, move |v| {
            let v = v.w(px(190.)).h_full().flex_col();
            if right {
                v.border_l_1()
            } else {
                v.border_r_1()
            }
        })
        .when(!vertical, |v| {
            v.w_full()
                .h(move || px(bar_height.get()))
                .flex_row()
                .border_b_1()
        })
        .min_w(px(0.))
        .flex_shrink_0()
        .items_center()
        .justify_between()
        .bg(|| theme().sidebar)
        .border_color(|| theme().border)
        .can_drop(accepts)
        .on_drop(move |e: &DragEvent| {
            if let Some(id) = super::compare::dragging(&e.value) {
                super::compare::drop_on_group(id, group.legacy_split());
            } else if let Some(source) = e.value.downcast_ref::<Tab>() {
                store::move_tab(source.index, source.group, group, None);
            }
        })
        .child(strip)
        .child(when(
            move || tabs.with(|tabs| tabs.len() > 1),
            move || {
                controls::icon_menu(Lucide::ChevronDown, "interaction.open_tabs", 24.).child(
                    dynamic(move || {
                        let indices = tabs.get();
                        store::navigation::recent_tabs()
                            .into_iter()
                            .filter(|idx| indices.contains(idx))
                            .map(|index| {
                                controls::context_menu_radio_action(
                                    move || Some(index) == store::pane_file_index(group),
                                    store::tab_title(index),
                                    None,
                                    || false,
                                    move || Tab { index, group }.activate(),
                                )
                                .into_element()
                            })
                            .collect::<Vec<_>>()
                    }),
                )
            },
        ))
        .child(when(
            move || {
                store::pane_file_index(group).is_some()
                    || super::compare::has_tabs(group.legacy_split())
            },
            move || {
                let tools = view().px_1p5().flex_row().items_center().gap_1();
                tools
                    .child(split_button(
                        group,
                        Lucide::Columns2,
                        "editor.split_right",
                        SplitDirection::Right,
                    ))
                    .child(split_button(
                        group,
                        Lucide::Rows2,
                        "editor.split_down",
                        SplitDirection::Down,
                    ))
                    .child(when(
                        move || store::group_ids().len() > 1,
                        move || {
                            let id = match group.index() {
                                0 => "editor.close_split".to_owned(),
                                _ => format!("{}{}", group.prefix(), "editor.close_split"),
                            };
                            view().test_id(&id).child(dynamic(move || {
                                let key = if store::focused_group() == group {
                                    "editor.close_split"
                                } else {
                                    "editor.close_group"
                                };
                                controls::command_button(
                                    Lucide::X,
                                    key,
                                    || false,
                                    move || store::close_editor_group(group),
                                )
                                .test_id(&format!("{id}.action"))
                                .into_element()
                            }))
                        },
                    ))
            },
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::{geometry::point, platform::Os};
    use nsh_testing::Headless;
    use std::path::PathBuf;

    #[component]
    fn Tabs() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_plugin_editor();
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(tab_bar(false))
            .child(when(|| store::split_mode().is_some(), || tab_bar(true)))
            .child(text(|| {
                format!(
                    "Tabs {:?} {:?}",
                    store::group_tabs(false),
                    store::group_tabs(true)
                )
            }))
            .child(text(|| format!("Preview {}", store::preview_tab(false, 1))))
            .child(
                nsh_base::button()
                    .on_press(|| {
                        store::close_tab(1);
                        store::preview_file(1);
                    })
                    .child(text("Open preview")),
            )
            .child(
                nsh_base::button()
                    .on_press(|| store::split_tab(1, SplitDirection::Right))
                    .child(text("Split")),
            )
            .child(
                nsh_base::button()
                    .on_press(|| store::update_active_content("changed".into()))
                    .child(text("Edit")),
            )
    }

    fn start() -> Headless {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Tabs>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
        Headless::start(config).unwrap()
    }

    #[component]
    fn Panes() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_plugin_editor_arkts("alpha");
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!(
                    "Panes {:?} {:?} split {}",
                    store::pane_content(false).as_str(),
                    store::pane_content(true).as_str(),
                    store::split_focused()
                )
            }))
            .child(text(|| format!("Caret {:?}", store::editor_cursor_pos())))
            .child(crate::editor::editor_pane())
    }

    fn open_split(direction: SplitDirection) -> Result<Headless, String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Panes>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:workspace-editor")?;
        app.press(match direction {
            SplitDirection::Right => "Split Right",
            SplitDirection::Down => "Split Down",
        })?;
        app.wait_for("id:split-editor")?;
        app.wait_for(r#"Panes "alpha" "alpha" split true"#)?;
        let primary = app.screen().layout("id:workspace-editor")?.unwrap().bounds;
        let secondary = app.screen().layout("id:split-editor")?.unwrap().bounds;
        assert!(primary.size.width > px(0.) && primary.size.height > px(0.));
        assert!(secondary.size.width > px(0.) && secondary.size.height > px(0.));
        match direction {
            SplitDirection::Right => assert!(primary.right() <= secondary.left()),
            SplitDirection::Down => assert!(primary.bottom() <= secondary.top()),
        }
        Ok(app)
    }

    #[test]
    fn a_new_split_copies_the_caret_and_unsplit_restores_the_original_view() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Panes>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:workspace-editor")?;
        app.press("id:editor-tab-0")?;
        app.press_key("right")?;
        app.wait_for("Caret (1, 2)")?;
        for direction in ["Split Right", "Split Down"] {
            app.press(direction)?;
            app.wait_for(r#"Panes "alpha" "alpha" split true"#)?;
            app.press_key("right")?;
            app.wait_for("Caret (1, 3)")?;
            app.press("Unsplit")?;
            app.wait_for(r#"Panes "alpha" "" split false"#)?;
            app.wait_for("Caret (1, 2)")?;
        }
        app.press_key("x")?;
        app.wait_for(r#"Panes "axlpha" "" split false"#)
    }

    #[test]
    fn closing_the_right_view_keeps_shared_edits_and_keyboard_focus() -> Result<(), String> {
        let mut app = open_split(SplitDirection::Right)?;
        app.press_key("x")?;
        app.wait_for(r#"Panes "xalpha" "xalpha" split true"#)?;
        app.wait_for("id:tab-unsaved")?;
        app.wait_for("id:split-tab-unsaved")?;
        app.press("id:split-close-tab-0")?;
        app.wait_for_gone("id:split-editor-tab-0", std::time::Duration::from_secs(1))?;
        app.wait_for(r#"Panes "xalpha" "" split false"#)?;
        app.wait_for("id:tab-unsaved")?;
        // This shortcut is only bound by a focused source editor. It also
        // verifies that the surviving NSH buffer has received the right edit.
        app.press_key("ctrl+d")?;
        app.wait_for(r#"Panes "xalpha\nxalpha" "" split false"#)
    }

    #[test]
    fn stacked_editors_route_input_and_undo_to_the_selected_group() -> Result<(), String> {
        let mut app = open_split(SplitDirection::Down)?;
        app.press_key("x")?;
        app.wait_for(r#"Panes "xalpha" "xalpha" split true"#)?;
        app.press("id:close-tab-0")?;
        app.wait_for("id:split-tab-unsaved")?;
        app.press("id:editor-tab-1")?;
        app.press_key("y")?;
        app.wait_for(r#"Panes "yabc" "xalpha" split false"#)?;
        app.press("id:split-editor-tab-0")?;
        app.press_key("ctrl+d")?;
        app.wait_for(r#"Panes "yabc" "xalpha\nxalpha" split true"#)?;
        app.press_key("ctrl+z")?;
        app.wait_for(r#"Panes "yabc" "xalpha" split true"#)?;
        app.press("id:editor-tab-1")?;
        app.press_key("ctrl+d")?;
        app.wait_for(r#"Panes "yabc\nyabc" "xalpha" split false"#)
    }

    fn drag_before(app: &mut Headless, from: &str, to: &str) -> Result<(), String> {
        let a = app.screen().layout(from)?.unwrap().bounds;
        let b = app.screen().layout(to)?.unwrap().bounds;
        app.drag(
            from,
            point(
                b.origin.x + b.size.width * 0.25 - a.origin.x - a.size.width * 0.5,
                b.origin.y + b.size.height * 0.5 - a.origin.y - a.size.height * 0.5,
            ),
            Default::default(),
        )
    }

    #[test]
    fn drag_reorders_a_group_and_transfers_a_tab_to_the_other_group() -> Result<(), String> {
        let mut app = start();
        app.wait_for("Tabs [0, 1] []")?;
        drag_before(&mut app, "id:editor-tab-1", "id:editor-tab-0")?;
        app.wait_for("Tabs [1, 0] []")?;
        app.press("Split")?;
        app.wait_for("id:split-editor-tab-1")?;
        drag_before(&mut app, "id:editor-tab-0", "id:split-editor-tab-1")?;
        app.wait_for("Tabs [1] [0, 1]")?;
        app.press("id:split-editor-tab-1")?;
        let tab = app
            .screen()
            .accessibility(Some("id:split-editor-tab-1"))?
            .unwrap();
        assert_eq!(tab.role, Some(AccessibilityRole::Tab));
        assert!(tab.selected && !tab.name.is_empty());
        let close = app
            .screen()
            .accessibility(Some("id:split-close-tab-1"))?
            .unwrap();
        assert!(close.name.contains(&tab.name));
        app.press("id:split-close-tab-1")?;
        app.wait_for("Tabs [1] [0]")
    }

    #[test]
    fn dropping_on_a_split_control_creates_the_destination_group() -> Result<(), String> {
        let mut app = start();
        app.wait_for("Tabs [0, 1] []")?;
        drag_before(&mut app, "id:editor-tab-1", "id:editor.split_down")?;
        app.wait_for("Tabs [0] [1]")?;
        app.wait_for("id:split-editor-tab-1")
    }

    #[test]
    fn dirty_indicator_keeps_tab_width_and_double_click_keeps_preview() -> Result<(), String> {
        let mut app = start();
        app.wait_for("id:editor-tab-1")?;
        let origin = app
            .screen()
            .layout("id:editor-tab-1")?
            .unwrap()
            .bounds
            .origin;
        app.press("Edit")?;
        app.wait_for("id:tab-unsaved")?;
        assert_eq!(
            origin,
            app.screen()
                .layout("id:editor-tab-1")?
                .unwrap()
                .bounds
                .origin
        );
        app.press("Open preview")?;
        app.wait_for("Preview true")?;
        app.press("id:editor-tab-1")?;
        app.wait_for("Preview true")?;
        app.press("id:editor-tab-1")?;
        app.wait_for("Preview false")
    }

    #[test]
    fn close_to_left_and_reopen_use_the_tab_menu_and_live_keymap() -> Result<(), String> {
        let mut app = start();
        app.wait_for("id:editor-tab-1")?;
        app.right_click("id:editor-tab-1")?;
        app.press("Close Tabs to the Left")?;
        app.wait_for("Tabs [1] []")?;
        app.press_key("cmd+shift+t")?;
        app.wait_for("id:editor-tab-0")
    }

    #[test]
    fn single_group_source_and_git_diff_enable_and_close_via_context_menu_across_themes()
    -> Result<(), String> {
        #[component]
        fn DiffBatchHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            plugins::initialize();
            store::seed_plugin_editor_arkts("alpha");
            store::close_tab(1);
            crate::workbench::apply_keymap(Default::default());
            crate::workbench::bind(false);
            plugins::vcs::diff_tabs::seed_preview(false, "active.ets");
            view()
                .size_full()
                .flex_col()
                .child(
                    view()
                        .flex_row()
                        .gap_1()
                        .child(crate::controls::secondary_button("Light Theme", || {
                            crate::theme::preview(
                                open_deveco_core::ThemeSettings {
                                    mode: open_deveco_core::ThemeMode::Light,
                                    ..Default::default()
                                },
                                None,
                            );
                        }))
                        .child(crate::controls::secondary_button("Dark Theme", || {
                            crate::theme::preview(
                                open_deveco_core::ThemeSettings {
                                    mode: open_deveco_core::ThemeMode::Dark,
                                    ..Default::default()
                                },
                                None,
                            );
                        }))
                        .child(crate::controls::secondary_button("Open Diff A", || {
                            plugins::vcs::diff_tabs::seed_preview(false, "active.ets");
                        })),
                )
                .child(text(|| {
                    let _ = theme();
                    let mode = if nsh_core::element::dark() {
                        "Dark"
                    } else {
                        "Light"
                    };
                    format!(
                        "{mode} Tabs {:?} diff {}",
                        store::group_tabs(false),
                        plugins::vcs::diff_tabs::has_preview(false)
                    )
                }))
                .child(crate::editor::editor_pane())
        }

        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<DiffBatchHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1200.), px(750.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Light Tabs [0] diff true")?;
        app.wait_for("id:git-diff-tab")?;

        // Light theme: 1 file tab + 1 Git diff preview enables Close Other & Close Right.
        app.press("Light Theme")?;
        app.wait_for("Light Tabs [0] diff true")?;
        app.right_click("id:editor-tab-0")?;
        app.wait_for("Close Other Tabs")?;
        assert!(app.screen().enabled("Close Other Tabs")?);
        assert!(app.screen().enabled("Close Tabs to the Right")?);
        assert!(!app.screen().enabled("Close Tabs to the Left")?);
        app.press("Close Tabs to the Right")?;
        app.wait_for("Light Tabs [0] diff false")?;
        app.wait_for_gone("id:git-diff-tab", std::time::Duration::from_secs(2))?;
        app.wait_for("id:editor-tab-0")?;

        // Dark theme: Close Other Tabs from the file tab closes the trailing Git diff tab.
        app.press("Dark Theme")?;
        app.press("Open Diff A")?;
        app.wait_for("Dark Tabs [0] diff true")?;
        app.wait_for("id:git-diff-tab")?;
        app.right_click("id:editor-tab-0")?;
        app.wait_for("Close Other Tabs")?;
        assert!(app.screen().enabled("Close Other Tabs")?);
        app.press("Close Other Tabs")?;
        app.wait_for("Dark Tabs [0] diff false")?;
        app.wait_for_gone("id:git-diff-tab", std::time::Duration::from_secs(2))?;

        // Context menu & keyboard close directly from the Git diff tab itself.
        app.press("Open Diff A")?;
        app.wait_for("Dark Tabs [0] diff true")?;
        app.wait_for("id:git-diff-tab")?;
        app.right_click("id:git-diff-tab")?;
        app.wait_for("Close Tabs to the Left")?;
        assert!(app.screen().enabled("Close Other Tabs")?);
        assert!(app.screen().enabled("Close Tabs to the Left")?);
        assert!(!app.screen().enabled("Close Tabs to the Right")?);
        app.press("Close Tabs to the Left")?;
        app.wait_for("Dark Tabs [] diff true")?;
        app.wait_for_gone("id:editor-tab-0", std::time::Duration::from_secs(2))?;
        app.press_key("cmd+w")?;
        app.wait_for("Dark Tabs [] diff false")?;
        app.wait_for_gone("id:git-diff-tab", std::time::Duration::from_secs(2))
    }

    #[test]
    fn split_group_batch_close_respects_pinned_dirty_cancel_and_other_group_diff_tabs()
    -> Result<(), String> {
        #[component]
        fn SplitDiffBatchHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            plugins::initialize();
            store::seed_test_files(&[
                ("p.ets", "pin", true, false),
                ("k.ets", "keep", false, false),
                ("d.ets", "draft", false, true),
                ("s.ets", "split", false, false),
            ]);
            store::select_file(1);
            store::split_tab_in(3, GroupId::PRIMARY, SplitDirection::Right, true);
            crate::workbench::apply_keymap(Default::default());
            crate::workbench::bind(false);
            plugins::vcs::diff_tabs::seed_preview(false, "a.ets");
            plugins::vcs::diff_tabs::seed_preview(true, "b.ets");
            store::focus_group(GroupId::PRIMARY);
            view()
                .size_full()
                .flex_col()
                .child(
                    view()
                        .flex_row()
                        .gap_1()
                        .child(crate::controls::secondary_button("Light Theme", || {
                            crate::theme::preview(
                                open_deveco_core::ThemeSettings {
                                    mode: open_deveco_core::ThemeMode::Light,
                                    ..Default::default()
                                },
                                None,
                            );
                        }))
                        .child(crate::controls::secondary_button("Dark Theme", || {
                            crate::theme::preview(
                                open_deveco_core::ThemeSettings {
                                    mode: open_deveco_core::ThemeMode::Dark,
                                    ..Default::default()
                                },
                                None,
                            );
                        })),
                )
                .child(text(|| {
                    let _ = theme();
                    let mode = if nsh_core::element::dark() {
                        "Dark"
                    } else {
                        "Light"
                    };
                    format!(
                        "{mode} A {:?} {} B {:?} {}",
                        store::group_tabs(false),
                        plugins::vcs::diff_tabs::has_preview(false),
                        store::group_tabs(true),
                        plugins::vcs::diff_tabs::has_preview(true),
                    )
                }))
                .child(crate::editor::editor_pane())
                .child(when(
                    crate::editor::close::is_open,
                    crate::editor::close::dialog,
                ))
        }

        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SplitDiffBatchHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1500.), px(800.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Light A [0, 1, 2] true B [3] true")?;
        app.wait_for("id:git-diff-tab")?;
        app.wait_for("id:split-git-diff-tab")?;

        // Dark theme: Cancel dirty close leaves Group A dirty + Git diff tabs intact.
        app.press("Dark Theme")?;
        app.wait_for("Dark A [0, 1, 2] true B [3] true")?;
        app.right_click("id:editor-tab-1")?;
        app.wait_for("Close Other Tabs")?;
        assert!(app.screen().enabled("Close Other Tabs")?);
        assert!(app.screen().enabled("Close Tabs to the Right")?);
        assert!(!app.screen().enabled("Close Tabs to the Left")?);
        app.press("Close Other Tabs")?;
        app.wait_for("id:close-cancel")?;
        app.wait_for("id:git-diff-tab")?;
        app.press("id:close-cancel")?;
        app.wait_for_gone("id:close-cancel", std::time::Duration::from_secs(1))?;
        app.wait_for("Dark A [0, 1, 2] true B [3] true")?;

        // Confirm discard: closes Group A dirty + diff tab, keeps pinned + target + Group B intact.
        app.right_click("id:editor-tab-1")?;
        app.wait_for("Close Tabs to the Right")?;
        app.press("Close Tabs to the Right")?;
        app.wait_for("id:close-discard")?;
        app.press("id:close-discard")?;
        app.wait_for("Dark A [0, 1] false B [3] true")?;
        app.wait_for_gone("id:git-diff-tab", std::time::Duration::from_secs(2))?;
        app.wait_for_gone("id:editor-tab-2", std::time::Duration::from_secs(2))?;
        app.wait_for("id:editor-tab-0")?;
        app.wait_for("id:editor-tab-1")?;
        app.wait_for("id:split-editor-tab-3")?;
        app.wait_for("id:split-git-diff-tab")?;

        // Light theme: batch close triggered from Group B's Git diff tab preserves Group A.
        app.press("Light Theme")?;
        app.wait_for("Light A [0, 1] false B [3] true")?;
        app.right_click("id:split-git-diff-tab")?;
        app.wait_for("Close Other Tabs")?;
        assert!(app.screen().enabled("Close Other Tabs")?);
        assert!(app.screen().enabled("Close Tabs to the Left")?);
        assert!(!app.screen().enabled("Close Tabs to the Right")?);
        app.press("Close Other Tabs")?;
        app.wait_for("Light A [0, 1] false B [] true")?;
        app.wait_for_gone("id:split-editor-tab-3", std::time::Duration::from_secs(2))?;
        app.wait_for("id:editor-tab-0")?;
        app.wait_for("id:split-git-diff-tab")?;
        app.press_key("cmd+w")?;
        app.wait_for("Light A [0, 1] false B [] false")?;
        app.wait_for_gone("id:split-git-diff-tab", std::time::Duration::from_secs(2))
    }

    #[test]
    fn nested_recursive_splits_form_three_columns_and_stacked_groups() -> Result<(), String> {
        // Three columns from the primary group, then a third column from the middle group.
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Panes>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1400.), px(750.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:workspace-editor")?;
        app.press("Split Right")?;
        app.wait_for("id:split-editor")?;
        app.press("id:split-editor.split_right.action")?;
        app.wait_for("id:pane2-editor")?;
        let first = app.screen().layout("id:workspace-editor")?.unwrap().bounds;
        let second = app.screen().layout("id:split-editor")?.unwrap().bounds;
        let third = app.screen().layout("id:pane2-editor")?.unwrap().bounds;
        assert!(
            first.size.width > px(0.) && second.size.width > px(0.) && third.size.width > px(0.)
        );
        assert!(first.right() <= second.left());
        assert!(second.right() <= third.left());

        // Left 1 + right top/bottom, then close the bottom group and merge it
        // into its sibling without closing the window.
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Panes>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:workspace-editor")?;
        app.press("Split Right")?;
        app.wait_for("id:split-editor")?;
        app.press("id:split-editor.split_down.action")?;
        app.wait_for("id:pane2-editor")?;
        let left = app.screen().layout("id:workspace-editor")?.unwrap().bounds;
        let top = app.screen().layout("id:split-editor")?.unwrap().bounds;
        let bottom = app.screen().layout("id:pane2-editor")?.unwrap().bounds;
        assert!(left.right() <= top.left());
        assert!(top.bottom() <= bottom.top());
        assert!(bottom.right() <= top.right() + px(1.));
        app.press("id:pane2-editor.close_split.action")?;
        app.wait_for_gone("id:pane2-editor", std::time::Duration::from_secs(2))?;
        app.wait_for("id:split-editor")
    }

    #[component]
    fn MaximizePanes() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_plugin_editor_arkts("alpha");
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!(
                    "MaxPanes max={} groups={} active={:?}",
                    store::editor_group_maximized(),
                    store::group_ids().len(),
                    store::active_file_index()
                )
            }))
            .child(crate::controls::secondary_button("Toggle Maximize", || {
                store::toggle_editor_maximize();
            }))
            .child(crate::controls::secondary_button("Close Max Group", || {
                store::close_editor_group(store::focused_group());
            }))
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn maximize_editor_group_hides_other_panes_and_preserves_tabs_across_files()
    -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MaximizePanes>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:workspace-editor")?;
        app.wait_for("MaxPanes max=false groups=1 active=Some(0)")?;

        app.press("Split Right")?;
        app.wait_for("id:split-editor")?;
        app.wait_for("MaxPanes max=false groups=2 active=Some(0)")?;
        let split_before = app.screen().layout("id:split-editor")?.unwrap().bounds;
        let primary_before = app.screen().layout("id:workspace-editor")?.unwrap().bounds;
        assert!(primary_before.size.width > px(0.) && split_before.size.width > px(0.));
        assert!(primary_before.right() <= split_before.left());

        // Focus the primary group and maximize it: the split group disappears
        // from the render tree while its tabs stay in the store.
        app.press("id:editor-tab-0")?;
        app.press("Toggle Maximize")?;
        app.wait_for("MaxPanes max=true groups=2 active=Some(0)")?;
        app.wait_for_gone("id:split-editor", std::time::Duration::from_secs(2))?;
        let maximized = app.screen().layout("id:workspace-editor")?.unwrap().bounds;
        assert!(maximized.size.width > split_before.size.width + primary_before.size.width * 0.5);
        app.wait_for("id:editor-tab-1")?;

        // Switching files inside the maximized group keeps it maximized.
        app.press("id:editor-tab-1")?;
        app.wait_for("MaxPanes max=true groups=2 active=Some(1)")?;
        app.wait_for("id:workspace-editor")?;
        app.wait_for_gone("id:split-editor", std::time::Duration::from_secs(2))?;

        // Normalize restores the two-pane geometry and both tab sets.
        app.press("Toggle Maximize")?;
        app.wait_for("MaxPanes max=false groups=2 active=Some(1)")?;
        app.wait_for("id:split-editor")?;
        let primary_after = app.screen().layout("id:workspace-editor")?.unwrap().bounds;
        let split_after = app.screen().layout("id:split-editor")?.unwrap().bounds;
        assert!((primary_after.size.width.0 - primary_before.size.width.0).abs() < 2.);
        assert!((split_after.size.width.0 - split_before.size.width.0).abs() < 2.);
        Ok(())
    }

    #[test]
    fn maximize_nested_three_pane_tree_and_closing_maximized_group_restores_layout()
    -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MaximizePanes>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:workspace-editor")?;
        app.press("Split Right")?;
        app.wait_for("id:split-editor")?;
        app.press("id:split-editor.split_down.action")?;
        app.wait_for("id:pane2-editor")?;
        app.wait_for("MaxPanes max=false groups=3 active=Some(0)")?;
        let left = app.screen().layout("id:workspace-editor")?.unwrap().bounds;
        let top = app.screen().layout("id:split-editor")?.unwrap().bounds;
        let bottom = app.screen().layout("id:pane2-editor")?.unwrap().bounds;
        assert!(left.right() <= top.left());
        assert!(top.bottom() <= bottom.top());

        // Maximize the nested bottom-right group.
        app.press("Toggle Maximize")?;
        app.wait_for("MaxPanes max=true groups=3 active=Some(0)")?;
        app.wait_for_gone("id:workspace-editor", std::time::Duration::from_secs(2))?;
        app.wait_for_gone("id:split-editor", std::time::Duration::from_secs(2))?;
        let expanded = app.screen().layout("id:pane2-editor")?.unwrap().bounds;
        assert!(expanded.size.width > left.size.width + top.size.width * 0.5);
        assert!(expanded.size.height > bottom.size.height * 1.5);

        // Normalize restores the nested three-pane geometry.
        app.press("Toggle Maximize")?;
        app.wait_for("MaxPanes max=false groups=3 active=Some(0)")?;
        app.wait_for("id:workspace-editor")?;
        app.wait_for("id:split-editor")?;
        let left = app.screen().layout("id:workspace-editor")?.unwrap().bounds;
        let top = app.screen().layout("id:split-editor")?.unwrap().bounds;
        let bottom = app.screen().layout("id:pane2-editor")?.unwrap().bounds;
        assert!(left.right() <= top.left());
        assert!(top.bottom() <= bottom.top());

        // Closing the maximized group restores a sane two-pane layout.
        app.press("Toggle Maximize")?;
        app.wait_for("MaxPanes max=true groups=3 active=Some(0)")?;
        app.press("Close Max Group")?;
        app.wait_for("MaxPanes max=false groups=2 active=Some(0)")?;
        app.wait_for_gone("id:pane2-editor", std::time::Duration::from_secs(2))?;
        app.wait_for("id:workspace-editor")?;
        app.wait_for("id:split-editor")?;
        let left = app.screen().layout("id:workspace-editor")?.unwrap().bounds;
        let right = app.screen().layout("id:split-editor")?.unwrap().bounds;
        assert!(left.right() <= right.left());
        assert!(left.size.width > px(0.) && right.size.width > px(0.));

        // Closing a maximized group down to one pane clears maximize state.
        app.press("Toggle Maximize")?;
        app.wait_for("MaxPanes max=true groups=2 active=Some(0)")?;
        app.press("Close Max Group")?;
        app.wait_for("MaxPanes max=false groups=1 active=Some(0)")?;
        app.wait_for_gone("id:split-editor", std::time::Duration::from_secs(2))?;
        app.wait_for("id:workspace-editor")?;
        Ok(())
    }

    #[test]
    fn tab_menu_splits_and_moves_tabs_between_groups() -> Result<(), String> {
        let mut app = start();
        app.wait_for("Tabs [0, 1] []")?;
        app.right_click("id:editor-tab-1")?;
        app.wait_for("Split and Move Right")?;
        app.wait_for("Move to Opposite Group")?;
        app.wait_for("Move Tab to New Window")?;
        app.press("Split and Move Right")?;
        app.wait_for("Tabs [0] [1]")?;
        app.right_click("id:split-editor-tab-1")?;
        app.press("Move to Opposite Group")?;
        app.wait_for("Tabs [0, 1] []")?;
        app.wait_for("id:editor-tab-1")
    }

    #[component]
    fn StyledTabs() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_plugin_editor();
        store::git::seed_status(
            PathBuf::from("inactive.rs"),
            open_deveco_core::plugin::ChangeKind::Modified,
        );
        store::seed_active_diagnostics(vec![open_deveco_core::Diagnostic {
            file: PathBuf::from("active.ets"),
            line: 1,
            column: 0,
            severity: open_deveco_core::DiagnosticSeverity::Error,
            message: "error".into(),
            code: None,
            range: None,
        }]);
        view()
            .size_full()
            .flex_col()
            .child(tab_bar(false))
            .child(text(|| format!("status {:?}", store::tab_git_status(1))))
            .child(text(|| format!("error {}", store::tab_has_error(0))))
            .child(text("Styled"))
    }

    #[test]
    fn tab_titles_reflect_git_status_and_error_underlines() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<StyledTabs>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(900.), px(600.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Styled")?;
        app.wait_for("status Some(Modified)")?;
        app.wait_for("error true")?;
        let error = app
            .screen()
            .span_style("id:editor-tab-0 >> text:/active\\.ets/")?;
        assert_eq!(error.decoration_style, nsh_core::DecorationStyle::Wavy);
        assert!(error.decoration_color.is_some());
        let modified = app
            .screen()
            .span_style("id:editor-tab-1 >> text:/inactive\\.rs/")?;
        assert_ne!(modified.color, error.color);
        Ok(())
    }

    fn positioned_tabs_fixture(position: open_deveco_core::model::TabPosition) -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_plugin_editor_arkts("alpha");
        store::quick_preference(|p| {
            let tabs = &mut p.editor_options.editor_tabs;
            tabs.position = position;
            tabs.layout = TabsLayout::MultipleRows;
        });
        view()
            .size_full()
            .flex_col()
            .child(crate::editor::editor_pane())
    }

    #[component]
    fn PositionedTabs() -> impl IntoElement {
        positioned_tabs_fixture(open_deveco_core::model::TabPosition::Left)
    }

    #[component]
    fn RightPositionedTabs() -> impl IntoElement {
        positioned_tabs_fixture(open_deveco_core::model::TabPosition::Right)
    }

    fn assert_vertical_tab_column(app: &mut Headless, side: &str) -> Result<(), String> {
        app.wait_for("id:workspace-editor")?;
        app.wait_for("id:editor-tab-0")?;
        app.wait_for("id:editor-tab-1")?;
        let tabs = app.screen().layout("id:editor-tabs")?.unwrap().bounds;
        let editor = app.screen().layout("id:workspace-editor")?.unwrap().bounds;
        match side {
            "left" => assert!(tabs.right() <= editor.left(), "{tabs:?} {editor:?}"),
            "right" => assert!(editor.right() <= tabs.left(), "{tabs:?} {editor:?}"),
            _ => unreachable!(),
        }
        let first = app
            .screen()
            .layout("id:editor-tab-0")?
            .ok_or_else(|| "missing first editor tab".to_owned())?
            .bounds;
        let second = app
            .screen()
            .layout("id:editor-tab-1")?
            .ok_or_else(|| "missing second editor tab".to_owned())?
            .bounds;
        assert!(first.size.width > px(0.) && first.size.height > px(0.));
        assert!(second.size.width > px(0.) && second.size.height > px(0.));
        // Legacy MultipleRows must still render one vertical column, not rows.
        assert!(
            (first.left().0 - second.left().0).abs() <= 1.0,
            "vertical tabs are not aligned: {first:?} {second:?}"
        );
        assert!(
            first.bottom() <= second.top() + px(1.0),
            "vertical tabs are not stacked: {first:?} {second:?}"
        );
        Ok(())
    }

    #[test]
    fn editor_tab_position_can_move_the_strip_to_the_side() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PositionedTabs>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
        let mut app = Headless::start(config).unwrap();
        assert_vertical_tab_column(&mut app, "left")
    }

    #[test]
    fn right_position_uses_a_single_vertical_column_for_legacy_multi_row_layout()
    -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RightPositionedTabs>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
        let mut app = Headless::start(config).unwrap();
        assert_vertical_tab_column(&mut app, "right")
    }

    #[component]
    fn TabCopyHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_workspace_symbol_fixture(
            PathBuf::from("/workspace/demo"),
            Vec::new(),
            vec![PathBuf::from(
                "/workspace/demo/UNIQUE_TAB_PATH_MARKER_323.ets",
            )],
        );
        store::select_file(0);
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(tab_bar(false))
            .child(text(|| format!("status={}", store::status_message())))
            .child(text(|| {
                let lines: Vec<_> = store::build_output::lines(store::build_output::Page::Build)
                    .into_iter()
                    .map(|l| l.to_string())
                    .collect();
                format!("build={}|{}", lines.len(), lines.join("\n"))
            }))
    }

    #[test]
    fn copy_path_line_keeps_path_out_of_status_and_build_output() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TabCopyHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("id:editor-tab-0")?;
        app.right_click("id:editor-tab-0")?;
        app.wait_for("Copy Path/Reference...")?;
        app.hover("Copy Path/Reference...")?;
        app.wait_for("Path with Line Number")?;
        app.press("Path with Line Number")?;
        app.wait_for("status=Copy requested")?;
        assert_eq!(
            app.screen().clipboard(),
            Some("/workspace/demo/UNIQUE_TAB_PATH_MARKER_323.ets:1")
        );
        assert!(
            !app.screen()
                .texts()
                .iter()
                .any(|t| t.starts_with("status=") && t.contains("UNIQUE_TAB_PATH_MARKER_323"))
        );
        assert!(app.screen().shows("build=0|"));
        Ok(())
    }

    fn split_cycle_shell() -> impl IntoElement {
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!(
                    "State G0 {:?} G1 {:?} focus {} active {:?} A={:?} B={:?}",
                    store::group_tabs(GroupId::PRIMARY),
                    store::group_tabs(GroupId::SPLIT),
                    store::focused_group().index(),
                    store::active_file_index(),
                    store::pane_content(GroupId::PRIMARY).as_str(),
                    store::pane_content(GroupId::SPLIT).as_str(),
                )
            }))
            .child(crate::editor::editor_pane())
    }

    #[component]
    fn ExclusiveRightHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_test_files(&[
            ("A.ets", "alpha", false, false),
            ("B.ets", "beta", false, false),
        ]);
        store::select_file(0);
        store::split_and_move_tab(1, GroupId::PRIMARY, SplitDirection::Right);
        store::focus_group(GroupId::PRIMARY);
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        crate::projects::after_render(|| {
            crate::plugins::EditorTarget::Primary.focus_source();
        });
        split_cycle_shell()
    }

    #[component]
    fn SharedDownHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_test_files(&[
            ("A.ets", "alpha", false, false),
            ("B.ets", "beta", false, false),
            ("Shared.ets", "shared", false, false),
        ]);
        store::select_file(0);
        store::split_and_move_tab(1, GroupId::PRIMARY, SplitDirection::Down);
        store::focus_group(GroupId::SPLIT);
        store::select_file(2);
        store::select_file(1);
        store::focus_group(GroupId::PRIMARY);
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        crate::projects::after_render(|| {
            crate::plugins::EditorTarget::Primary.focus_source();
        });
        split_cycle_shell()
    }

    fn splitter_nav_summary(
        focus: usize,
        active: Option<usize>,
        cursors: [(u32, u32); 3],
        alpha: &str,
        bravo: &str,
    ) -> String {
        format!(
            "Nav focus {focus} active {active:?} ids [GroupId(0), GroupId(1), GroupId(2)] tabs [0] [0] [1] cursors {:?} {:?} {:?} A={alpha:?} B={bravo:?} enabled true",
            cursors[0], cursors[1], cursors[2],
        )
    }

    #[component]
    fn SplitterNavigationHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_test_files(&[
            ("A.ets", "alpha\nbeta", false, false),
            ("B.ets", "bravo", false, false),
        ]);
        store::select_file(0);
        store::split_and_move_tab(1, GroupId::PRIMARY, SplitDirection::Right);
        store::split_tab_in(0, GroupId::SPLIT, SplitDirection::Down, false);
        store::move_tab(1, GroupId::SPLIT, GroupId(2), None);
        store::close_target_tab(GroupId(2), store::TabTarget::File(0));
        store::focus_group(GroupId::PRIMARY);
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        crate::projects::after_render(|| {
            crate::plugins::EditorTarget::Primary.focus_source();
        });
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                splitter_nav_summary(
                    store::focused_group().index(),
                    store::active_file_index(),
                    [
                        store::pane_cursor(GroupId::PRIMARY),
                        store::pane_cursor(GroupId::SPLIT),
                        store::pane_cursor(GroupId(2)),
                    ],
                    store::pane_content(GroupId::PRIMARY).as_str(),
                    store::pane_content(GroupId(2)).as_str(),
                )
            }))
            .child(crate::controls::secondary_button("Resize Splits", || {
                store::set_split_weights(&[], &[3.0, 1.0]);
                store::set_split_weights(&[1], &[4.0, 1.0]);
            }))
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn splitter_navigation_cycles_nested_groups_and_keeps_selections_and_content()
    -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            SplitterNavigationHarness,
        >());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1400.), px(760.));
        let mut app = Headless::start(config).unwrap();

        let alpha = "alpha\nbeta";
        app.wait_for(&splitter_nav_summary(
            0,
            Some(0),
            [(0, 0), (0, 0), (0, 0)],
            alpha,
            "bravo",
        ))?;
        app.wait_for("id:workspace-editor")?;
        app.wait_for("id:split-editor")?;
        app.wait_for("id:pane2-editor")?;
        app.press("id:editor-tab-0")?;

        // Primary moves its selection in the shared file.
        app.press_key("right")?;
        app.wait_for(&splitter_nav_summary(
            0,
            Some(0),
            [(0, 1), (0, 0), (0, 0)],
            alpha,
            "bravo",
        ))?;

        // Next splitter moves real keyboard focus into Split without moving tabs.
        app.press_key("mod+alt+right")?;
        app.wait_for(&splitter_nav_summary(
            1,
            Some(0),
            [(0, 1), (0, 0), (0, 0)],
            alpha,
            "bravo",
        ))?;
        app.press_key("right")?;
        app.press_key("right")?;
        app.wait_for(&splitter_nav_summary(
            1,
            Some(0),
            [(0, 1), (0, 2), (0, 0)],
            alpha,
            "bravo",
        ))?;

        // Previous splitter returns to Primary with its own selection intact.
        app.press_key("mod+alt+left")?;
        app.wait_for(&splitter_nav_summary(
            0,
            Some(0),
            [(0, 1), (0, 2), (0, 0)],
            alpha,
            "bravo",
        ))?;
        app.press_key("right")?;
        app.wait_for(&splitter_nav_summary(
            0,
            Some(0),
            [(0, 2), (0, 2), (0, 0)],
            alpha,
            "bravo",
        ))?;

        // Moving forward again keeps Split's independent selection.
        app.press_key("mod+alt+right")?;
        app.wait_for(&splitter_nav_summary(
            1,
            Some(0),
            [(0, 2), (0, 2), (0, 0)],
            alpha,
            "bravo",
        ))?;
        app.press_key("right")?;
        app.wait_for(&splitter_nav_summary(
            1,
            Some(0),
            [(0, 2), (0, 3), (0, 0)],
            alpha,
            "bravo",
        ))?;

        // The nested third group owns an independent file.
        app.press_key("mod+alt+right")?;
        app.wait_for(&splitter_nav_summary(
            2,
            Some(1),
            [(0, 2), (0, 3), (0, 0)],
            alpha,
            "bravo",
        ))?;
        app.press_key("right")?;
        app.wait_for(&splitter_nav_summary(
            2,
            Some(1),
            [(0, 2), (0, 3), (0, 1)],
            alpha,
            "bravo",
        ))?;

        // Forward wraps to Primary; backward wraps to the last group. Resizing
        // the nested splitters keeps the same order and state.
        app.press_key("mod+alt+right")?;
        app.wait_for(&splitter_nav_summary(
            0,
            Some(0),
            [(0, 2), (0, 3), (0, 1)],
            alpha,
            "bravo",
        ))?;
        app.press("Resize Splits")?;
        app.press_key("mod+alt+left")?;
        app.wait_for(&splitter_nav_summary(
            2,
            Some(1),
            [(0, 2), (0, 3), (0, 1)],
            alpha,
            "bravo",
        ))?;
        app.press_key("right")?;
        app.wait_for(&splitter_nav_summary(
            2,
            Some(1),
            [(0, 2), (0, 3), (0, 2)],
            alpha,
            "bravo",
        ))?;
        app.wait_for("id:editor-tab-0")?;
        app.wait_for("id:split-editor-tab-0")?;
        app.wait_for("id:pane2-editor-tab-1")
    }

    #[component]
    fn SingleSplitterNavigationHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_test_files(&[("A.ets", "alpha", false, false)]);
        store::select_file(0);
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        crate::projects::after_render(|| {
            crate::plugins::EditorTarget::Primary.focus_source();
        });
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!(
                    "Single focus {} active {:?} ids {:?} cursors {:?} content {:?} enabled {}",
                    store::focused_group().index(),
                    store::active_file_index(),
                    store::group_ids(),
                    store::pane_cursor(GroupId::PRIMARY),
                    store::pane_content(GroupId::PRIMARY).as_str(),
                    store::can_cycle_groups(),
                )
            }))
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn splitter_navigation_is_disabled_with_a_single_group() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            SingleSplitterNavigationHarness,
        >());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1000.), px(700.));
        let mut app = Headless::start(config).unwrap();
        let state = r#"Single focus 0 active Some(0) ids [GroupId(0)] cursors (0, 0) content "alpha" enabled false"#;
        app.wait_for(state)?;
        app.wait_for("id:workspace-editor")?;
        app.press_key("mod+alt+right")?;
        app.wait_for(state)?;
        app.press_key("mod+alt+left")?;
        app.wait_for(state)?;
        Ok(())
    }

    #[test]
    fn ctrl_tab_preserves_split_membership_and_moves_real_editor_focus_across_themes()
    -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let mut light_tabs_bg = None;
        let mut dark_tabs_bg = None;

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            // 1. Horizontal (Left/Right) exclusive split: Primary=[0], Split=[1].
            let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
                ExclusiveRightHarness,
            >());
            config.environment.os = Os::MacOs;
            config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            config.environment.color_scheme = scheme;
            config.viewport = nsh_engine::Size::new(px(1200.), px(780.));
            let mut app = Headless::start(config).unwrap();

            app.wait_for("id:editor-tab-0")?;
            app.wait_for("id:split-editor-tab-1")?;
            app.wait_for(r#"State G0 [0] G1 [1] focus 0 active Some(0) A="alpha" B="beta""#)?;
            app.wait_for_gone("id:editor-tab-1", timeout)?;
            app.wait_for_gone("id:split-editor-tab-0", timeout)?;
            let left = app.screen().layout("id:workspace-editor")?.unwrap().bounds;
            let right = app.screen().layout("id:split-editor")?.unwrap().bounds;
            assert!(left.right() <= right.left());

            let tab_bg = app
                .screen()
                .view_style("id:editor-tabs")?
                .and_then(|s| s.background_color);
            assert!(tab_bg.is_some());
            if scheme == nsh_core::platform::ColorScheme::Light {
                light_tabs_bg = tab_bg;
            } else {
                dark_tabs_bg = tab_bg;
            }

            // Ctrl+Tab focuses Split without copying B.ets into Primary; real input lands in Split editor.
            app.press_key("ctrl+tab")?;
            app.wait_for(r#"State G0 [0] G1 [1] focus 1 active Some(1) A="alpha" B="beta""#)?;
            app.wait_for_gone("id:editor-tab-1", timeout)?;
            app.press_key("z")?;
            app.wait_for(r#"State G0 [0] G1 [1] focus 1 active Some(1) A="alpha" B="zbeta""#)?;

            // Ctrl+Shift+Tab returns focus to Primary without copying A.ets into Split.
            app.press_key("ctrl+shift+tab")?;
            app.wait_for(r#"State G0 [0] G1 [1] focus 0 active Some(0) A="alpha" B="zbeta""#)?;
            app.wait_for_gone("id:split-editor-tab-0", timeout)?;
            app.press_key("q")?;
            app.wait_for(r#"State G0 [0] G1 [1] focus 0 active Some(0) A="qalpha" B="zbeta""#)?;
            drop(app);

            // 2. Vertical (Top/Bottom) split with Shared.ets open in both groups + exclusive A.ets & B.ets.
            let mut down_config =
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SharedDownHarness>());
            down_config.environment.os = Os::MacOs;
            down_config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            down_config.environment.color_scheme = scheme;
            down_config.viewport = nsh_engine::Size::new(px(1200.), px(780.));
            let mut down_app = Headless::start(down_config).unwrap();

            down_app.wait_for("id:editor-tab-0")?;
            down_app.wait_for("id:editor-tab-2")?;
            down_app.wait_for("id:split-editor-tab-2")?;
            down_app.wait_for("id:split-editor-tab-1")?;
            down_app.wait_for_gone("id:editor-tab-1", timeout)?;
            down_app.wait_for_gone("id:split-editor-tab-0", timeout)?;
            let top = down_app
                .screen()
                .layout("id:workspace-editor")?
                .unwrap()
                .bounds;
            let bottom = down_app.screen().layout("id:split-editor")?.unwrap().bounds;
            assert!(top.bottom() <= bottom.top());
            down_app.wait_for(
                r#"State G0 [0, 2] G1 [1, 2] focus 0 active Some(0) A="alpha" B="beta""#,
            )?;

            // Multi-step Ctrl+Tab & Ctrl+Shift+Tab across Shared.ets + exclusive A/B without duplicating tabs:
            // Cycle [0 (A), 1 (B), 2 (Shared)] steps A -> B(Split) -> Shared(Split) -> A(Primary)
            // -> Shared(Primary) -> B(Split) -> edit Split -> A(Primary) -> edit Primary.
            down_app.press_key("ctrl+tab")?;
            down_app.wait_for(
                r#"State G0 [0, 2] G1 [1, 2] focus 1 active Some(1) A="alpha" B="beta""#,
            )?;
            down_app.press_key("ctrl+tab")?;
            down_app.wait_for(
                r#"State G0 [0, 2] G1 [1, 2] focus 1 active Some(2) A="alpha" B="shared""#,
            )?;
            down_app.press_key("ctrl+tab")?;
            down_app.wait_for(
                r#"State G0 [0, 2] G1 [1, 2] focus 0 active Some(0) A="alpha" B="shared""#,
            )?;
            down_app.press_key("ctrl+shift+tab")?;
            down_app.wait_for(
                r#"State G0 [0, 2] G1 [1, 2] focus 0 active Some(2) A="shared" B="shared""#,
            )?;
            down_app.press_key("ctrl+shift+tab")?;
            down_app.wait_for(
                r#"State G0 [0, 2] G1 [1, 2] focus 1 active Some(1) A="shared" B="beta""#,
            )?;
            down_app.press_key("x")?;
            down_app.wait_for(
                r#"State G0 [0, 2] G1 [1, 2] focus 1 active Some(1) A="shared" B="xbeta""#,
            )?;
            down_app.press_key("ctrl+shift+tab")?;
            down_app.wait_for(
                r#"State G0 [0, 2] G1 [1, 2] focus 0 active Some(0) A="alpha" B="xbeta""#,
            )?;
            down_app.press_key("w")?;
            down_app.wait_for(
                r#"State G0 [0, 2] G1 [1, 2] focus 0 active Some(0) A="walpha" B="xbeta""#,
            )?;
        }

        assert_ne!(light_tabs_bg, dark_tabs_bg);
        Ok(())
    }

    fn set_close_position(position: CloseButtonPosition) {
        store::quick_preference(move |p| {
            p.editor_options.editor_tabs.close_button_position = position;
        });
    }

    fn set_mark_modified(show: bool) {
        store::quick_preference(move |p| {
            p.editor_options.editor_tabs.mark_modified = show;
        });
    }

    #[component]
    fn CloseButtonHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_test_files(&[
            ("a.ets", "alpha", false, false),
            ("b.ets", "beta", false, false),
            ("c.ets", "gamma", false, false),
        ]);
        store::select_file(0);
        store::split_tab_in(2, GroupId::PRIMARY, SplitDirection::Right, true);
        store::focus_group(GroupId::PRIMARY);
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(crate::controls::secondary_button("Close Left", || {
                        set_close_position(CloseButtonPosition::Left)
                    }))
                    .child(crate::controls::secondary_button("Close Right", || {
                        set_close_position(CloseButtonPosition::Right)
                    }))
                    .child(crate::controls::secondary_button("Close None", || {
                        set_close_position(CloseButtonPosition::None)
                    }))
                    .child(crate::controls::secondary_button("Edit Primary", || {
                        store::focus_group(GroupId::PRIMARY);
                        store::update_active_content("edited".into());
                    }))
                    .child(crate::controls::secondary_button("Edit Split", || {
                        store::focus_group(GroupId::SPLIT);
                        store::update_active_content("edited".into());
                    }))
                    .child(crate::controls::secondary_button("Mark Off", || {
                        set_mark_modified(false)
                    }))
                    .child(crate::controls::secondary_button("Mark On", || {
                        set_mark_modified(true)
                    })),
            )
            .child(text(|| {
                format!(
                    "close {:?} tabs {:?} {:?}",
                    store::editor_pref(|p| p.editor_options.editor_tabs.close_button_position),
                    store::group_tabs(false),
                    store::group_tabs(true)
                )
            }))
            .child(text(|| {
                format!(
                    "focus {} active {:?}",
                    store::focused_group().index(),
                    store::active_file_index()
                )
            }))
            .child(text(|| {
                format!(
                    "mark {} dirty {} {}",
                    store::editor_pref(|p| p.editor_options.editor_tabs.mark_modified) as u8,
                    store::is_tab_dirty(0) as u8,
                    store::is_tab_dirty(2) as u8
                )
            }))
            .child(crate::editor::editor_pane())
    }

    fn start_close_button_harness() -> Result<Headless, String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<CloseButtonHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1300.), px(800.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("close Right tabs [0, 1] [2]")?;
        app.wait_for("id:editor-tab-0")?;
        app.wait_for("id:editor-tab-1")?;
        app.wait_for("id:split-editor-tab-2")?;
        Ok(app)
    }

    #[test]
    fn close_button_position_left_right_none_applies_in_all_split_groups() -> Result<(), String> {
        let mut app = start_close_button_harness()?;
        app.wait_for("id:close-tab-0")?;
        app.wait_for("id:close-tab-1")?;
        app.wait_for("id:split-close-tab-2")?;

        let pairs = [
            ("id:close-tab-0", "id:editor-tab-0"),
            ("id:close-tab-1", "id:editor-tab-1"),
            ("id:split-close-tab-2", "id:split-editor-tab-2"),
        ];
        for (close, tab) in pairs {
            let close_bounds = app.screen().layout(close)?.unwrap().bounds;
            let tab_bounds = app.screen().layout(tab)?.unwrap().bounds;
            assert!(
                tab_bounds.right() <= close_bounds.left() + px(1.),
                "default right close must trail {tab}: {tab_bounds:?} {close_bounds:?}"
            );
        }

        app.press("Close Left")?;
        app.wait_for("close Left tabs [0, 1] [2]")?;
        for (close, tab) in pairs {
            let close_bounds = app.screen().layout(close)?.unwrap().bounds;
            let tab_bounds = app.screen().layout(tab)?.unwrap().bounds;
            assert!(
                close_bounds.right() <= tab_bounds.left() + px(1.),
                "left close must lead {tab}: {close_bounds:?} {tab_bounds:?}"
            );
        }

        app.press("Close None")?;
        app.wait_for("close None tabs [0, 1] [2]")?;
        for (close, _) in pairs {
            app.wait_for_gone(close, std::time::Duration::from_secs(1))?;
        }
        app.wait_for("id:editor-tab-0")?;
        app.wait_for("id:editor-tab-1")?;
        app.wait_for("id:split-editor-tab-2")?;

        app.press("Close Right")?;
        app.wait_for("close Right tabs [0, 1] [2]")?;
        for (close, tab) in pairs {
            app.wait_for(close)?;
            let close_bounds = app.screen().layout(close)?.unwrap().bounds;
            let tab_bounds = app.screen().layout(tab)?.unwrap().bounds;
            assert!(tab_bounds.right() <= close_bounds.left() + px(1.));
        }
        Ok(())
    }

    #[test]
    fn hidden_close_keeps_dirty_indicators_accessibility_and_title_layout() -> Result<(), String> {
        let mut app = start_close_button_harness()?;
        let title_bounds = app.screen().layout("id:tab-title-0")?.unwrap().bounds;
        let split_title_bounds = app.screen().layout("id:split-tab-title-2")?.unwrap().bounds;

        app.press("Edit Primary")?;
        app.wait_for("id:tab-unsaved")?;
        let edited_title = app.screen().layout("id:tab-title-0")?.unwrap().bounds;
        assert_eq!(title_bounds.origin, edited_title.origin);
        assert_eq!(title_bounds.size.width.0, edited_title.size.width.0);
        assert_eq!(title_bounds.size.height.0, edited_title.size.height.0);

        app.press("Close None")?;
        app.wait_for("close None tabs [0, 1] [2]")?;
        app.wait_for_gone("id:close-tab-0", std::time::Duration::from_secs(1))?;
        app.wait_for_gone("id:split-close-tab-2", std::time::Duration::from_secs(1))?;
        app.wait_for("id:tab-unsaved")?;
        let hidden_title = app.screen().layout("id:tab-title-0")?.unwrap().bounds;
        assert_eq!(title_bounds.origin, hidden_title.origin);
        assert_eq!(title_bounds.size.width.0, hidden_title.size.width.0);
        assert_eq!(title_bounds.size.height.0, hidden_title.size.height.0);

        let dirty = app.screen().accessibility(Some("id:tab-unsaved"))?.unwrap();
        assert!(dirty.name.contains("Unsaved changes"));
        let tab = app
            .screen()
            .accessibility(Some("id:editor-tab-0"))?
            .unwrap();
        assert_eq!(tab.role, Some(AccessibilityRole::Tab));
        assert!(tab.selected);
        assert!(!tab.name.is_empty());

        app.press("Edit Split")?;
        app.wait_for("focus 1 active Some(2)")?;
        app.wait_for("id:split-tab-unsaved")?;
        let edited_split_title = app.screen().layout("id:split-tab-title-2")?.unwrap().bounds;
        assert_eq!(split_title_bounds.origin, edited_split_title.origin);
        assert_eq!(
            split_title_bounds.size.width.0,
            edited_split_title.size.width.0
        );
        assert_eq!(
            split_title_bounds.size.height.0,
            edited_split_title.size.height.0
        );
        let split_dirty = app
            .screen()
            .accessibility(Some("id:split-tab-unsaved"))?
            .unwrap();
        assert!(split_dirty.name.contains("Unsaved changes"));
        Ok(())
    }

    #[test]
    fn hidden_close_still_closes_from_context_menu_and_shortcut() -> Result<(), String> {
        let mut app = start_close_button_harness()?;
        app.press("Close None")?;
        app.wait_for("close None tabs [0, 1] [2]")?;
        app.wait_for_gone("id:close-tab-1", std::time::Duration::from_secs(1))?;
        app.wait_for_gone("id:split-close-tab-2", std::time::Duration::from_secs(1))?;

        app.right_click("id:editor-tab-1")?;
        app.wait_for("Close Tab")?;
        app.press("Close Tab")?;
        app.wait_for("close None tabs [0] [2]")?;

        app.press("id:split-editor-tab-2")?;
        app.wait_for("focus 1 active Some(2)")?;
        app.press_key("cmd+w")?;
        app.wait_for("close None tabs [0] []")?;
        Ok(())
    }

    #[test]
    fn hidden_mark_keeps_dirty_state_alignment_and_accessibility_in_split_panes()
    -> Result<(), String> {
        let mut app = start_close_button_harness()?;
        app.wait_for("mark 1 dirty 0 0")?;
        app.press("Edit Primary")?;
        app.press("Edit Split")?;
        app.wait_for("mark 1 dirty 1 1")?;
        app.wait_for("id:tab-unsaved")?;
        app.wait_for("id:split-tab-unsaved")?;

        for position in ["Right", "Left", "None"] {
            app.press(&format!("Close {position}"))?;
            app.wait_for(&format!("close {position} tabs [0, 1] [2]"))?;
            app.press("Mark On")?;
            app.wait_for("mark 1 dirty 1 1")?;
            app.wait_for("id:tab-unsaved")?;
            app.wait_for("id:split-tab-unsaved")?;
            let title = bounds_of(&app, "id:tab-title-0")?;
            let split_title = bounds_of(&app, "id:split-tab-title-2")?;
            let tab = app
                .screen()
                .accessibility(Some("id:editor-tab-0"))?
                .unwrap();
            assert_eq!(tab.role, Some(AccessibilityRole::Tab));
            assert!(!tab.name.is_empty());

            app.press("Mark Off")?;
            app.wait_for("mark 0 dirty 1 1")?;
            app.wait_for_gone("id:tab-unsaved", std::time::Duration::from_secs(1))?;
            app.wait_for_gone("id:split-tab-unsaved", std::time::Duration::from_secs(1))?;
            assert_eq!(title, bounds_of(&app, "id:tab-title-0")?);
            assert_eq!(split_title, bounds_of(&app, "id:split-tab-title-2")?);
            assert_eq!(
                app.screen()
                    .accessibility_description("id:editor-tab-0")?
                    .as_deref(),
                Some("Unsaved changes"),
                "{position}: hidden marker keeps dirty accessibility state"
            );
            assert_eq!(
                app.screen()
                    .accessibility_description("id:split-editor-tab-2")?
                    .as_deref(),
                Some("Unsaved changes")
            );
            assert!(
                app.screen()
                    .accessibility_state("id:split-editor-tab-2")?
                    .selected,
                "{position}: hidden marker keeps the selected tab state"
            );
            let tab = app
                .screen()
                .accessibility(Some("id:editor-tab-0"))?
                .unwrap();
            assert_eq!(tab.role, Some(AccessibilityRole::Tab));
            assert!(!tab.name.is_empty());
            app.press("Mark On")?;
            app.wait_for("mark 1 dirty 1 1")?;
            app.wait_for("id:tab-unsaved")?;
            app.wait_for("id:split-tab-unsaved")?;
            assert_eq!(title, bounds_of(&app, "id:tab-title-0")?);
            assert_eq!(split_title, bounds_of(&app, "id:split-tab-title-2")?);
            assert_eq!(
                app.screen().accessibility_description("id:editor-tab-0")?,
                None
            );
        }
        Ok(())
    }

    fn bounds_of(app: &Headless, selector: &str) -> Result<Bounds<Points>, String> {
        app.screen()
            .layout(selector)?
            .map(|layout| layout.bounds)
            .ok_or_else(|| format!("missing {selector}"))
    }

    #[component]
    fn PinnedRowTabs() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_test_files(&[
            ("alpha.ets", "a", false, false),
            ("beta.ets", "b", false, false),
            ("gamma.ets", "c", false, false),
            ("delta.ets", "d", false, false),
        ]);
        store::select_file(0);
        store::quick_preference(|p| {
            p.editor_options.editor_tabs.pinned_separate_row = true;
        });
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(tab_bar(false))
            .child(text(|| format!("Tabs {:?}", store::group_tabs(false))))
    }

    #[test]
    fn separate_pinned_row_orders_pin_unpin_and_closes_pinned_tabs() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PinnedRowTabs>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("Tabs [0, 1, 2, 3]")?;
        assert!(app.screen().layout("id:editor-pinned-tabs")?.is_none());

        app.right_click("id:editor-tab-1")?;
        app.wait_for("Pin Tab")?;
        app.press("Pin Tab")?;
        app.wait_for("Tabs [1, 0, 2, 3]")?;
        app.wait_for("id:editor-pinned-tabs")?;
        let row = bounds_of(&app, "id:editor-pinned-tabs")?;
        let tab1 = bounds_of(&app, "id:editor-tab-1")?;
        let tab0 = bounds_of(&app, "id:editor-tab-0")?;
        let tab2 = bounds_of(&app, "id:editor-tab-2")?;
        let tab3 = bounds_of(&app, "id:editor-tab-3")?;
        assert!(tab1.top() >= row.top() - px(1.0) && tab1.bottom() <= row.bottom() + px(1.0));
        assert!(
            tab1.bottom() <= tab0.top() + px(1.0),
            "pinned row should sit above regular tabs: {tab1:?} {tab0:?}"
        );
        assert!((tab0.top().0 - tab2.top().0).abs() <= 1.0);
        assert!((tab2.top().0 - tab3.top().0).abs() <= 1.0);
        assert!(tab0.left() < tab2.left() && tab2.left() < tab3.left());

        app.right_click("id:editor-tab-3")?;
        app.wait_for("Pin Tab")?;
        app.press("Pin Tab")?;
        app.wait_for("Tabs [1, 3, 0, 2]")?;
        let tab1 = bounds_of(&app, "id:editor-tab-1")?;
        let tab3 = bounds_of(&app, "id:editor-tab-3")?;
        let tab0 = bounds_of(&app, "id:editor-tab-0")?;
        let tab2 = bounds_of(&app, "id:editor-tab-2")?;
        assert!((tab1.top().0 - tab3.top().0).abs() <= 1.0);
        assert!(tab1.left() < tab3.left());
        assert!(tab3.bottom() <= tab0.top() + px(1.0));
        assert!((tab0.top().0 - tab2.top().0).abs() <= 1.0);
        assert!(tab0.left() < tab2.left());

        app.right_click("id:editor-tab-1")?;
        app.wait_for("Unpin Tab")?;
        app.press("Unpin Tab")?;
        app.wait_for("Tabs [3, 1, 0, 2]")?;
        let tab3 = bounds_of(&app, "id:editor-tab-3")?;
        let tab1 = bounds_of(&app, "id:editor-tab-1")?;
        let tab0 = bounds_of(&app, "id:editor-tab-0")?;
        let tab2 = bounds_of(&app, "id:editor-tab-2")?;
        assert!(tab3.bottom() <= tab1.top() + px(1.0));
        assert!((tab1.top().0 - tab0.top().0).abs() <= 1.0);
        assert!((tab0.top().0 - tab2.top().0).abs() <= 1.0);
        assert!(tab1.left() < tab0.left() && tab0.left() < tab2.left());

        app.press("id:close-tab-3")?;
        app.wait_for("Tabs [1, 0, 2]")?;
        app.wait_for_gone("id:editor-tab-3", std::time::Duration::from_secs(1))?;
        app.wait_for_gone("id:editor-pinned-tabs", std::time::Duration::from_secs(1))?;
        let tab1 = bounds_of(&app, "id:editor-tab-1")?;
        let tab0 = bounds_of(&app, "id:editor-tab-0")?;
        assert!((tab1.top().0 - tab0.top().0).abs() <= 1.0);
        assert!(tab1.left() < tab0.left());
        Ok(())
    }

    #[component]
    fn CloseAllPinnedTabs() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_test_files(&[
            ("pinned.ets", "p", false, false),
            ("one.ets", "1", false, false),
            ("two.ets", "2", false, false),
        ]);
        store::select_file(0);
        store::toggle_pin_tab(0);
        store::quick_preference(|p| {
            p.editor_options.editor_tabs.pinned_separate_row = true;
        });
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(tab_bar(false))
            .child(text(|| format!("Tabs {:?}", store::group_tabs(false))))
    }

    #[test]
    fn close_all_tabs_from_separate_pinned_row_keeps_pinned_then_closes_it() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<CloseAllPinnedTabs>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1000.), px(700.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("Tabs [0, 1, 2]")?;
        app.wait_for("id:editor-pinned-tabs")?;
        app.right_click("id:editor-tab-1")?;
        app.wait_for("Close All Tabs")?;
        assert!(app.screen().enabled("Close All Tabs")?);
        app.press("Close All Tabs")?;
        app.wait_for("Tabs [0]")?;
        app.wait_for_gone("id:editor-tab-1", std::time::Duration::from_secs(1))?;
        app.wait_for_gone("id:editor-tab-2", std::time::Duration::from_secs(1))?;
        app.wait_for("id:editor-tab-0")?;
        app.wait_for("id:editor-pinned-tabs")?;

        app.press("id:close-tab-0")?;
        app.wait_for("Tabs []")?;
        app.wait_for_gone("id:editor-tab-0", std::time::Duration::from_secs(1))?;
        app.wait_for_gone("id:editor-pinned-tabs", std::time::Duration::from_secs(1))
    }

    #[component]
    fn ReadOnlyBatchTabs() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_test_files(&[
            ("editable.ets", "a", false, false),
            ("readonly.ets", "b", false, false),
            ("pinned.ets", "c", true, false),
            ("dirty-readonly.ets", "d", false, true),
            ("oh_modules/dep/index.ets", "e", false, false),
        ]);
        for index in [1, 2, 3] {
            store::select_file(index);
            store::format::toggle_lock();
        }
        store::select_file(0);
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(tab_bar(false))
            .child(text(|| format!("Tabs {:?}", store::group_tabs(false))))
    }

    #[test]
    fn close_read_only_tabs_in_tab_menu_keeps_editable_pinned_and_dirty_tabs() -> Result<(), String>
    {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ReadOnlyBatchTabs>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("Tabs [0, 1, 2, 3, 4]")?;
        app.right_click("id:editor-tab-1")?;
        app.wait_for("Close All Read-Only")?;
        assert!(app.screen().enabled("Close All Read-Only")?);
        app.press("Close All Read-Only")?;
        app.wait_for("Tabs [0, 2, 3]")?;
        app.wait_for("id:editor-tab-0")?;
        app.wait_for_gone("id:editor-tab-1", std::time::Duration::from_secs(1))?;
        app.wait_for_gone("id:editor-tab-4", std::time::Duration::from_secs(1))?;
        app.wait_for("id:editor-tab-2")?;
        app.wait_for("id:editor-tab-3")?;

        app.right_click("id:editor-tab-0")?;
        app.wait_for("Close All Read-Only")?;
        assert!(!app.screen().enabled("Close All Read-Only")?);
        Ok(())
    }

    #[component]
    fn PinnedBatchTabs() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_test_files(&[("one.ets", "1", true, false), ("two.ets", "2", true, false)]);
        store::select_file(0);
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(tab_bar(false))
            .child(text(|| format!("Tabs {:?}", store::group_tabs(false))))
    }

    #[test]
    fn two_pinned_tabs_disable_close_all_tabs_in_tab_menu() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PinnedBatchTabs>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("Tabs [0, 1]")?;
        app.right_click("id:editor-tab-0")?;
        app.wait_for("Close All Tabs")?;
        assert!(!app.screen().enabled("Close All Tabs")?);
        assert!(!app.screen().enabled("Close All Read-Only")?);
        Ok(())
    }

    #[component]
    fn PinnedOverflowTabs() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_test_files(&[
            ("pinned-long-file-name-one.ets", "a", false, false),
            ("pinned-long-file-name-two.ets", "b", false, false),
            ("pinned-long-file-name-three.ets", "c", false, false),
            ("unpinned-file-four.ets", "d", false, false),
            ("unpinned-file-five.ets", "e", false, false),
            ("unpinned-file-six.ets", "f", false, false),
            ("kept-unpinned-file-seven.ets", "g", false, false),
            ("kept-unpinned-file-eight.ets", "h", false, false),
        ]);
        store::select_file(0);
        for index in 0..3 {
            store::toggle_pin_tab(index);
        }
        store::quick_preference(|p| {
            let tabs = &mut p.editor_options.editor_tabs;
            tabs.pinned_separate_row = true;
            tabs.limit = 5;
        });
        store::select_file(7);
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(tab_bar(false))
            .child(text(|| format!("Tabs {:?}", store::group_tabs(false))))
    }

    #[test]
    fn separate_pinned_row_scrolls_overflow_and_honors_tab_limit() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PinnedOverflowTabs>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(520.), px(700.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("Tabs [0, 1, 2, 6, 7]")?;
        for gone in ["id:editor-tab-3", "id:editor-tab-4", "id:editor-tab-5"] {
            assert!(
                app.screen().layout(gone)?.is_none(),
                "{gone} should be capped"
            );
        }
        app.wait_for("id:editor-pinned-tabs")?;
        let bar = bounds_of(&app, "id:editor-tabs")?;
        let row = bounds_of(&app, "id:editor-pinned-tabs")?;
        assert!(row.left() >= bar.left() - px(1.0));
        assert!(row.right() <= bar.right() + px(1.0));
        let tab0 = bounds_of(&app, "id:editor-tab-0")?;
        let tab1 = bounds_of(&app, "id:editor-tab-1")?;
        let tab2 = bounds_of(&app, "id:editor-tab-2")?;
        let tab6 = bounds_of(&app, "id:editor-tab-6")?;
        let tab7 = bounds_of(&app, "id:editor-tab-7")?;
        assert!((tab0.top().0 - tab1.top().0).abs() <= 1.0);
        assert!((tab1.top().0 - tab2.top().0).abs() <= 1.0);
        assert!(tab0.left() < tab1.left() && tab1.left() < tab2.left());
        assert!(tab2.bottom() <= tab6.top() + px(1.0));
        assert!((tab6.top().0 - tab7.top().0).abs() <= 1.0);
        assert!(tab6.left() < tab7.left());

        let before = tab1;
        app.scroll("id:editor-pinned-tabs", px(120.))?;
        let after = bounds_of(&app, "id:editor-tab-1")?;
        assert!(
            after.left() < before.left() - px(60.),
            "pinned row did not scroll horizontally: {before:?} {after:?}"
        );
        let regular = bounds_of(&app, "id:editor-tab-6")?;
        assert!((regular.top().0 - tab6.top().0).abs() <= 1.0);
        Ok(())
    }

    #[component]
    fn PinnedRowSplitTabs() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_test_files(&[
            ("A.ets", "a", false, false),
            ("B.ets", "b", false, false),
            ("C.ets", "c", false, false),
            ("D.ets", "d", false, false),
            ("E.ets", "e", false, false),
            ("F.ets", "f", false, false),
        ]);
        store::select_file(0);
        store::toggle_pin_tab(0);
        store::toggle_pin_tab(2);
        store::split_tab_in(3, GroupId::PRIMARY, SplitDirection::Right, true);
        store::move_tab(4, GroupId::PRIMARY, GroupId::SPLIT, None);
        store::move_tab(5, GroupId::PRIMARY, GroupId::SPLIT, None);
        store::toggle_pin_tab(3);
        store::toggle_pin_tab(4);
        store::quick_preference(|p| {
            p.editor_options.editor_tabs.pinned_separate_row = true;
        });
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!(
                    "Split {:?} {:?}",
                    store::group_tabs(GroupId::PRIMARY),
                    store::group_tabs(GroupId::SPLIT)
                )
            }))
            .child(
                view()
                    .flex_row()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.))
                            .h_full()
                            .flex_col()
                            .child(tab_bar(false)),
                    )
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.))
                            .h_full()
                            .flex_col()
                            .child(tab_bar(true)),
                    ),
            )
    }

    #[test]
    fn separate_pinned_rows_render_independently_in_split_panes() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PinnedRowSplitTabs>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1200.), px(700.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("Split [0, 2, 1] [3, 4, 5]")?;
        app.wait_for("id:editor-pinned-tabs")?;
        app.wait_for("id:split-editor-pinned-tabs")?;
        let primary_bar = bounds_of(&app, "id:editor-tabs")?;
        let split_bar = bounds_of(&app, "id:split-editor-tabs")?;
        let primary_row = bounds_of(&app, "id:editor-pinned-tabs")?;
        let split_row = bounds_of(&app, "id:split-editor-pinned-tabs")?;
        assert!(primary_row.right() <= split_row.left() + px(1.0));
        assert!(split_bar.left() >= primary_bar.right() - px(1.0));

        let tab0 = bounds_of(&app, "id:editor-tab-0")?;
        let tab2 = bounds_of(&app, "id:editor-tab-2")?;
        let tab1 = bounds_of(&app, "id:editor-tab-1")?;
        let tab3 = bounds_of(&app, "id:split-editor-tab-3")?;
        let tab4 = bounds_of(&app, "id:split-editor-tab-4")?;
        let tab5 = bounds_of(&app, "id:split-editor-tab-5")?;
        assert!((tab0.top().0 - tab2.top().0).abs() <= 1.0);
        assert!(tab0.left() < tab2.left());
        assert!(tab2.bottom() <= tab1.top() + px(1.0));
        assert!((tab3.top().0 - tab4.top().0).abs() <= 1.0);
        assert!(tab3.left() < tab4.left());
        assert!(tab4.bottom() <= tab5.top() + px(1.0));
        assert!(tab3.left() >= split_row.left() - px(1.0));
        assert!(tab0.left() >= primary_row.left() - px(1.0));
        assert!(tab0.right() <= split_row.left() + px(1.0));
        Ok(())
    }

    #[component]
    fn BottomPinnedRowTabs() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_plugin_editor_arkts("alpha");
        store::select_file(0);
        store::toggle_pin_tab(0);
        store::quick_preference(|p| {
            let tabs = &mut p.editor_options.editor_tabs;
            tabs.position = open_deveco_core::model::TabPosition::Bottom;
            tabs.pinned_separate_row = true;
        });
        view()
            .size_full()
            .flex_col()
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn bottom_tab_bar_renders_pinned_row_above_regular_tabs() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<BottomPinnedRowTabs>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("id:editor-tabs")?;
        app.wait_for("id:editor-pinned-tabs")?;
        app.wait_for("id:editor-tab-0")?;
        app.wait_for("id:editor-tab-1")?;
        let editor = bounds_of(&app, "id:workspace-editor")?;
        let bar = bounds_of(&app, "id:editor-tabs")?;
        let row = bounds_of(&app, "id:editor-pinned-tabs")?;
        let tab0 = bounds_of(&app, "id:editor-tab-0")?;
        let tab1 = bounds_of(&app, "id:editor-tab-1")?;
        assert!(
            editor.bottom() <= bar.top() + px(1.0),
            "bottom tab bar should sit below the editor: {editor:?} {bar:?}"
        );
        assert!(row.top() >= bar.top() - px(1.0) && row.bottom() <= bar.bottom() + px(1.0));
        assert!(tab0.bottom() <= tab1.top() + px(1.0));
        Ok(())
    }

    fn disabled_pinned_row_fixture(
        position: open_deveco_core::model::TabPosition,
    ) -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_plugin_editor_arkts("alpha");
        store::select_file(0);
        store::toggle_pin_tab(0);
        store::quick_preference(|p| {
            let tabs = &mut p.editor_options.editor_tabs;
            tabs.position = position;
            tabs.pinned_separate_row = true;
        });
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!(
                    "stored {} enabled {}",
                    store::editor_pref(|p| p.editor_options.editor_tabs.pinned_separate_row),
                    store::editor_pref(|p| p.editor_options.editor_tabs.pinned_row_enabled())
                )
            }))
            .child(crate::editor::editor_pane())
    }

    #[component]
    fn LeftDisabledPinnedRow() -> impl IntoElement {
        disabled_pinned_row_fixture(open_deveco_core::model::TabPosition::Left)
    }

    #[component]
    fn RightDisabledPinnedRow() -> impl IntoElement {
        disabled_pinned_row_fixture(open_deveco_core::model::TabPosition::Right)
    }

    #[component]
    fn HiddenDisabledPinnedRow() -> impl IntoElement {
        disabled_pinned_row_fixture(open_deveco_core::model::TabPosition::None)
    }

    #[test]
    fn pinned_row_is_disabled_for_vertical_and_hidden_positions() -> Result<(), String> {
        for side in ["left", "right"] {
            let mut config = if side == "left" {
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LeftDisabledPinnedRow>())
            } else {
                nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RightDisabledPinnedRow>())
            };
            config.environment.os = Os::Linux;
            config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
            let mut app = Headless::start(config).unwrap();
            app.wait_for("stored true enabled false")?;
            assert_vertical_tab_column(&mut app, side)?;
            assert!(
                app.screen().layout("id:editor-pinned-tabs")?.is_none(),
                "{side} tab strip must ignore the separate pinned row preference"
            );
        }

        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<HiddenDisabledPinnedRow>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1100.), px(750.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("stored true enabled false")?;
        app.wait_for("id:workspace-editor")?;
        assert!(app.screen().layout("id:editor-tabs")?.is_none());
        assert!(app.screen().layout("id:editor-pinned-tabs")?.is_none());
        assert!(app.screen().layout("id:editor-tab-0")?.is_none());
        Ok(())
    }

    fn set_small_font(value: bool) {
        store::quick_preference(move |p| {
            p.editor_options.editor_tabs.small_font = value;
        });
    }

    fn set_interface_font_size(size: u16) {
        store::quick_preference(move |p| {
            p.interface.font_size = size;
        });
    }

    fn set_tab_position(position: open_deveco_core::model::TabPosition) {
        store::quick_preference(move |p| {
            p.editor_options.editor_tabs.position = position;
        });
    }

    fn tab_center_y(bounds: Bounds<Points>) -> f32 {
        bounds.origin.y.0 + bounds.size.height.0 * 0.5
    }

    fn tab_bounds_inside(inner: Bounds<Points>, outer: Bounds<Points>, tolerance: f32) -> bool {
        inner.left().0 >= outer.left().0 - tolerance
            && inner.right().0 <= outer.right().0 + tolerance
            && inner.top().0 >= outer.top().0 - tolerance
            && inner.bottom().0 <= outer.bottom().0 + tolerance
    }

    fn wait_tab_font(app: &mut Headless, selector: &str, size: f32) -> Result<(), String> {
        let target = selector.strip_prefix("id:").unwrap_or(selector);
        app.wait_until(
            &format!("{selector} label font {size}"),
            std::time::Duration::from_secs(2),
            |screen| {
                screen.layout_nodes().iter().any(|node| {
                    node.test_id.as_deref() == Some(target)
                        && node.text.as_ref().is_some_and(|text| {
                            text.text
                                .spans
                                .first()
                                .is_some_and(|span| (span.style.font_size.0 - size).abs() < 0.15)
                        })
                })
            },
        )
    }

    fn wait_tab_bounds(
        app: &mut Headless,
        what: &str,
        selector: &str,
        done: impl Fn(Bounds<Points>) -> bool,
    ) -> Result<(), String> {
        app.wait_until(what, std::time::Duration::from_secs(2), |screen| {
            screen
                .layout(selector)
                .ok()
                .flatten()
                .is_some_and(|layout| done(layout.bounds))
        })
    }

    fn wait_tab_bar_height(
        app: &mut Headless,
        selector: &str,
        expected: f32,
    ) -> Result<(), String> {
        wait_tab_bounds(
            app,
            &format!("{selector} row height {expected}"),
            selector,
            |bounds| (bounds.size.height.0 - expected).abs() <= 0.75,
        )
    }

    fn wait_close_name(app: &mut Headless, selector: &str, needle: &str) -> Result<(), String> {
        app.wait_until(
            &format!("{selector} label contains {needle}"),
            std::time::Duration::from_secs(2),
            |screen| {
                screen
                    .accessibility(Some(selector))
                    .ok()
                    .flatten()
                    .is_some_and(|node| node.name.contains(needle))
            },
        )
    }

    #[component]
    fn SmallFontSplitHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_test_files(&[
            ("alpha.ets", "const smallFontTabProbe = 1;\n", false, true),
            ("beta.ets", "const beta = 2;\n", false, false),
            ("gamma.ets", "const gamma = 3;\n", false, true),
        ]);
        store::quick_preference(|p| {
            let tabs = &mut p.editor_options.editor_tabs;
            tabs.small_font = false;
            tabs.position = open_deveco_core::model::TabPosition::Top;
            tabs.layout = TabsLayout::Scroll;
            tabs.close_button_position = CloseButtonPosition::Right;
            p.interface.font_size = 14;
        });
        store::select_file(0);
        store::split_tab_in(2, GroupId::PRIMARY, SplitDirection::Right, true);
        store::focus_group(GroupId::PRIMARY);
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .child(crate::controls::secondary_button("Small On", || {
                        set_small_font(true)
                    }))
                    .child(crate::controls::secondary_button("Small Off", || {
                        set_small_font(false)
                    }))
                    .child(crate::controls::secondary_button("Ui 14", || {
                        set_interface_font_size(14)
                    }))
                    .child(crate::controls::secondary_button("Ui 21", || {
                        set_interface_font_size(21)
                    })),
            )
            .child(text(|| {
                format!(
                    "small font {}",
                    store::editor_pref(|p| p.editor_options.editor_tabs.small_font) as u8
                )
            }))
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn small_font_shrinks_labels_rows_icons_and_close_controls_across_splits_and_scaling()
    -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SmallFontSplitHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1300.), px(800.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("id:editor-tabs")?;
        app.wait_for("id:split-editor-tabs")?;
        app.wait_for("id:tab-title-0")?;
        app.wait_for("id:split-tab-title-2")?;
        app.wait_for("id:tab-unsaved")?;
        app.wait_for("id:split-tab-unsaved")?;
        app.wait_for("id:tab-icon-0")?;
        app.wait_for("id:split-tab-icon-2")?;
        app.wait_for("text:/smallFontTabProbe/")?;
        wait_tab_font(&mut app, "id:tab-title-0", 13.5)?;
        wait_tab_font(&mut app, "id:split-tab-title-2", 13.5)?;
        wait_tab_bar_height(&mut app, "id:editor-tabs", 40.0)?;
        wait_tab_bar_height(&mut app, "id:split-editor-tabs", 40.0)?;

        let normal_bar = bounds_of(&app, "id:editor-tabs")?;
        let normal_split_bar = bounds_of(&app, "id:split-editor-tabs")?;
        let normal_item = bounds_of(&app, "id:editor-tab-0")?;
        let normal_split_item = bounds_of(&app, "id:split-editor-tab-2")?;
        let normal_close = bounds_of(&app, "id:close-tab-0")?;
        let normal_split_close = bounds_of(&app, "id:split-close-tab-2")?;
        let normal_dot = bounds_of(&app, "id:tab-unsaved")?;
        let normal_split_dot = bounds_of(&app, "id:split-tab-unsaved")?;
        let normal_icon = bounds_of(&app, "id:tab-icon-0")?;
        let normal_split_icon = bounds_of(&app, "id:split-tab-icon-2")?;
        let editor_selector = "id:workspace-editor >> text:/smallFontTabProbe/";
        app.wait_until(
            "small-font editor probe",
            std::time::Duration::from_secs(2),
            |screen| screen.span_style(editor_selector).is_ok(),
        )?;
        let normal_editor = app.screen().span_style(editor_selector)?;

        assert!((normal_bar.size.height.0 - normal_split_bar.size.height.0).abs() <= 0.5);
        assert!(normal_item.size.height.0 > 36.0, "{normal_item:?}");
        assert!(normal_close.size.width.0 >= 17.5);
        assert!(normal_dot.size.width.0 >= 6.5);
        assert!(normal_icon.size.width.0 >= 14.5);

        app.press("Small On")?;
        app.wait_for("small font 1")?;
        wait_tab_font(&mut app, "id:tab-title-0", 12.0)?;
        wait_tab_font(&mut app, "id:split-tab-title-2", 12.0)?;
        wait_tab_bar_height(&mut app, "id:editor-tabs", 34.0)?;
        wait_tab_bar_height(&mut app, "id:split-editor-tabs", 34.0)?;

        let small_bar = bounds_of(&app, "id:editor-tabs")?;
        let small_split_bar = bounds_of(&app, "id:split-editor-tabs")?;
        let small_item = bounds_of(&app, "id:editor-tab-0")?;
        let small_split_item = bounds_of(&app, "id:split-editor-tab-2")?;
        let small_close = bounds_of(&app, "id:close-tab-0")?;
        let small_split_close = bounds_of(&app, "id:split-close-tab-2")?;
        let small_dot = bounds_of(&app, "id:tab-unsaved")?;
        let small_split_dot = bounds_of(&app, "id:split-tab-unsaved")?;
        let small_icon = bounds_of(&app, "id:tab-icon-0")?;
        let small_split_icon = bounds_of(&app, "id:split-tab-icon-2")?;

        assert!(small_bar.size.height.0 < normal_bar.size.height.0 - 3.0);
        assert!(small_split_bar.size.height.0 < normal_split_bar.size.height.0 - 3.0);
        assert!((small_bar.size.height.0 - small_split_bar.size.height.0).abs() <= 0.5);
        assert!(small_item.size.height.0 < normal_item.size.height.0);
        assert!(small_split_item.size.height.0 < normal_split_item.size.height.0);
        assert!((small_item.size.height.0 - small_split_item.size.height.0).abs() <= 0.5);
        assert!(
            tab_bounds_inside(small_item, small_bar, 1.0),
            "{small_item:?} {small_bar:?}"
        );
        assert!(
            tab_bounds_inside(small_split_item, small_split_bar, 1.0),
            "{small_split_item:?} {small_split_bar:?}"
        );
        assert!((small_close.size.width.0 - 16.0).abs() <= 0.5);
        assert!((small_close.size.height.0 - 16.0).abs() <= 0.5);
        assert!((small_split_close.size.width.0 - 16.0).abs() <= 0.5);
        assert!(small_close.size.width.0 < normal_close.size.width.0);
        assert!(small_split_close.size.width.0 < normal_split_close.size.width.0);
        assert!((tab_center_y(small_close) - tab_center_y(small_item)).abs() <= 1.5);
        assert!((tab_center_y(small_split_close) - tab_center_y(small_split_item)).abs() <= 1.5);
        assert!((small_dot.size.width.0 - 6.0).abs() <= 0.5);
        assert!((small_dot.size.height.0 - 6.0).abs() <= 0.5);
        assert!(small_dot.size.width.0 < normal_dot.size.width.0);
        assert!(small_split_dot.size.width.0 < normal_split_dot.size.width.0);
        assert!((small_split_dot.size.width.0 - 6.0).abs() <= 0.5);
        assert!(small_icon.size.width.0 < normal_icon.size.width.0);
        assert!((small_icon.size.width.0 - 13.0).abs() <= 0.5);
        assert!(small_split_icon.size.width.0 < normal_split_icon.size.width.0);
        assert!(small_dot.size.height.0 <= small_close.size.height.0);
        let close_center = tab_center_y(small_close);
        let split_close_center = tab_center_y(small_split_close);
        assert!(
            (tab_center_y(small_dot) - close_center).abs() <= 1.0,
            "primary dirty dot is not centered with the close button"
        );
        assert!(
            (tab_center_y(small_split_dot) - split_close_center).abs() <= 1.0,
            "split dirty dot is not centered with the close button"
        );
        assert!(
            (tab_center_y(small_item) - close_center).abs() <= 1.5,
            "primary close button is not centered in the tab row"
        );
        assert!(
            (tab_center_y(small_split_item) - split_close_center).abs() <= 1.5,
            "split close button is not centered in the tab row"
        );
        let small_title = bounds_of(&app, "id:tab-title-0")?;
        let split_small_title = bounds_of(&app, "id:split-tab-title-2")?;
        assert!((tab_center_y(small_title) - close_center).abs() <= 1.5);
        assert!((tab_center_y(split_small_title) - split_close_center).abs() <= 1.5);
        assert!(tab_bounds_inside(small_title, small_item, 1.0));
        assert!(tab_bounds_inside(split_small_title, small_split_item, 1.0));
        let small_editor = app.screen().span_style(editor_selector)?;
        assert!((small_editor.font_size.0 - normal_editor.font_size.0).abs() < 0.01);
        assert!((small_editor.line_height.0 - normal_editor.line_height.0).abs() < 0.01);

        app.set_environment("interface font size", |env| env.font_scale = 1.5)?;
        app.press("Ui 21")?;
        app.wait_for("small font 1")?;
        wait_tab_font(&mut app, "id:tab-title-0", 18.0)?;
        wait_tab_font(&mut app, "id:split-tab-title-2", 18.0)?;
        wait_tab_bar_height(&mut app, "id:editor-tabs", 54.0)?;
        wait_tab_bar_height(&mut app, "id:split-editor-tabs", 54.0)?;
        let scaled_small_bar = bounds_of(&app, "id:editor-tabs")?;
        let scaled_small_split_bar = bounds_of(&app, "id:split-editor-tabs")?;
        let scaled_small_title = bounds_of(&app, "id:tab-title-0")?;
        let scaled_small_split_title = bounds_of(&app, "id:split-tab-title-2")?;
        assert!(scaled_small_bar.size.height.0 > small_bar.size.height.0);
        assert!(scaled_small_bar.size.height.0 < 54.75);
        let scaled_small_item = bounds_of(&app, "id:editor-tab-0")?;
        let scaled_small_split_item = bounds_of(&app, "id:split-editor-tab-2")?;
        assert!(tab_bounds_inside(
            scaled_small_title,
            scaled_small_item,
            1.0
        ));
        assert!(tab_bounds_inside(
            scaled_small_split_title,
            scaled_small_split_item,
            1.0
        ));
        assert!(tab_bounds_inside(scaled_small_title, scaled_small_bar, 1.0));
        assert!(tab_bounds_inside(
            scaled_small_split_title,
            scaled_small_split_bar,
            1.0
        ));

        app.press("Small Off")?;
        app.wait_for("small font 0")?;
        wait_tab_font(&mut app, "id:tab-title-0", 20.25)?;
        wait_tab_font(&mut app, "id:split-tab-title-2", 20.25)?;
        wait_tab_bar_height(&mut app, "id:editor-tabs", 63.0)?;
        wait_tab_bar_height(&mut app, "id:split-editor-tabs", 63.0)?;
        let scaled_normal_bar = bounds_of(&app, "id:editor-tabs")?;
        assert!(scaled_normal_bar.size.height.0 > scaled_small_bar.size.height.0);
        let scaled_editor = app.screen().span_style(editor_selector)?;
        assert!((scaled_editor.font_size.0 - normal_editor.font_size.0).abs() < 0.01);
        app.set_environment("interface font size", |env| env.font_scale = 1.0)?;
        app.press("Ui 14")?;
        app.wait_for("small font 0")?;
        Ok(())
    }

    #[component]
    fn SmallFontPositionHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_test_files(&[
            (
                "一个非常非常长的中文文件名用于验证窄分栏标签显示.ets",
                "const cnProbe = 1;\n",
                false,
                false,
            ),
            (
                "очень-длинное-русское-имя-файла-для-узкой-панели-вкладок.ets",
                "const ruProbe = 2;\n",
                false,
                false,
            ),
            (
                "very-long-english-file-name-for-narrow-split-tab-readability-check.ets",
                "const enProbe = 3;\n",
                false,
                false,
            ),
            (
                "另一个同样很长的中文名称用于右侧分栏标签示例.ets",
                "const cnSplitProbe = 4;\n",
                false,
                false,
            ),
        ]);
        store::quick_preference(|p| {
            let tabs = &mut p.editor_options.editor_tabs;
            tabs.small_font = false;
            tabs.position = open_deveco_core::model::TabPosition::Top;
            tabs.layout = TabsLayout::Squeeze;
            tabs.close_button_position = CloseButtonPosition::Right;
            p.interface.font_size = 14;
        });
        store::select_file(0);
        store::split_tab_in(2, GroupId::PRIMARY, SplitDirection::Right, true);
        store::move_tab(3, GroupId::PRIMARY, GroupId::SPLIT, None);
        store::focus_group(GroupId::PRIMARY);
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        let button = |label: &'static str, run: fn()| crate::controls::secondary_button(label, run);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .child(button("Small On", || set_small_font(true)))
                    .child(button("Small Off", || set_small_font(false)))
                    .child(button("Pos Top", || {
                        set_tab_position(open_deveco_core::model::TabPosition::Top)
                    }))
                    .child(button("Pos Bottom", || {
                        set_tab_position(open_deveco_core::model::TabPosition::Bottom)
                    }))
                    .child(button("Pos Left", || {
                        set_tab_position(open_deveco_core::model::TabPosition::Left)
                    }))
                    .child(button("Pos Right", || {
                        set_tab_position(open_deveco_core::model::TabPosition::Right)
                    }))
                    .child(button("Pos None", || {
                        set_tab_position(open_deveco_core::model::TabPosition::None)
                    }))
                    .child(button("Lang En", || {
                        store::set_ui_language(crate::i18n::LanguageOption::En)
                    }))
                    .child(button("Lang ZhCn", || {
                        store::set_ui_language(crate::i18n::LanguageOption::ZhCn)
                    }))
                    .child(button("Lang Ru", || {
                        store::set_ui_language(crate::i18n::LanguageOption::Ru)
                    })),
            )
            .child(text(|| {
                format!(
                    "layout {} {:?} {:?}",
                    store::editor_pref(|p| p.editor_options.editor_tabs.small_font) as u8,
                    store::editor_pref(|p| p.editor_options.editor_tabs.position),
                    store::editor_pref(|p| p.editor_options.editor_tabs.effective_layout()),
                )
            }))
            .child(crate::editor::editor_pane())
    }

    fn assert_small_title_readable(
        app: &Headless,
        title_selector: &str,
        item_selector: &str,
        max_width: f32,
        label: &str,
    ) -> Result<Bounds<Points>, String> {
        let title = bounds_of(app, title_selector)?;
        let item = bounds_of(app, item_selector)?;
        assert!(
            title.size.width.0 >= 24.0 - 0.5,
            "{label} title is shorter than the minimum readable width: {title:?}"
        );
        assert!(
            title.size.width.0 <= max_width + 1.0,
            "{label} title exceeds its width limit: {title:?}"
        );
        assert!(
            tab_bounds_inside(title, item, 1.0),
            "{label} title escapes its tab item: {title:?} {item:?}"
        );
        assert!(
            title.size.height.0 <= item.size.height.0 + 0.5,
            "{label} title is taller than its row: {title:?} {item:?}"
        );
        Ok(title)
    }

    #[test]
    fn small_font_applies_to_positions_splits_locales_and_long_names() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SmallFontPositionHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(960.), px(720.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("layout 0 Top Squeeze")?;
        app.wait_for("id:editor-tabs")?;
        app.wait_for("id:split-editor-tabs")?;
        app.wait_for("id:tab-title-0")?;
        app.wait_for("id:tab-title-1")?;
        app.wait_for("id:split-tab-title-2")?;
        app.wait_for("id:split-tab-title-3")?;
        for selector in [
            "id:tab-title-0",
            "id:tab-title-1",
            "id:split-tab-title-2",
            "id:split-tab-title-3",
        ] {
            wait_tab_font(&mut app, selector, 13.5)?;
        }
        wait_tab_bar_height(&mut app, "id:editor-tabs", 40.0)?;
        wait_tab_bar_height(&mut app, "id:split-editor-tabs", 40.0)?;
        let normal_primary = assert_small_title_readable(
            &app,
            "id:tab-title-0",
            "id:editor-tab-0",
            280.0,
            "normal primary",
        )?;
        let normal_split = assert_small_title_readable(
            &app,
            "id:split-tab-title-2",
            "id:split-editor-tab-2",
            280.0,
            "normal split",
        )?;
        let normal_item = bounds_of(&app, "id:editor-tab-0")?;

        app.press("Small On")?;
        app.wait_for("layout 1 Top Squeeze")?;
        for selector in [
            "id:tab-title-0",
            "id:tab-title-1",
            "id:split-tab-title-2",
            "id:split-tab-title-3",
        ] {
            wait_tab_font(&mut app, selector, 12.0)?;
        }
        wait_tab_bar_height(&mut app, "id:editor-tabs", 34.0)?;
        wait_tab_bar_height(&mut app, "id:split-editor-tabs", 34.0)?;
        let small_primary = assert_small_title_readable(
            &app,
            "id:tab-title-0",
            "id:editor-tab-0",
            280.0,
            "small primary",
        )?;
        let small_split = assert_small_title_readable(
            &app,
            "id:split-tab-title-2",
            "id:split-editor-tab-2",
            280.0,
            "small split",
        )?;
        let small_item = bounds_of(&app, "id:editor-tab-0")?;
        let small_split_item = bounds_of(&app, "id:split-editor-tab-2")?;
        assert!(small_primary.size.width.0 >= normal_primary.size.width.0 - 0.5);
        assert!(small_split.size.width.0 >= normal_split.size.width.0 - 0.5);
        assert!(
            small_primary.size.width.0 / 12.0 > normal_primary.size.width.0 / 13.5,
            "small font should fit more characters in the same title limit"
        );
        assert!(
            small_split.size.width.0 / 12.0 > normal_split.size.width.0 / 13.5,
            "small split font should fit more characters in the same title limit"
        );
        assert!(small_item.size.height.0 < normal_item.size.height.0);
        assert!((small_item.size.height.0 - small_split_item.size.height.0).abs() <= 0.5);

        // Chinese UI locale with a long Chinese filename stays small and readable.
        app.press("Lang ZhCn")?;
        wait_close_name(&mut app, "id:close-tab-0", "关闭标签")?;
        wait_tab_font(&mut app, "id:tab-title-0", 12.0)?;
        wait_tab_font(&mut app, "id:split-tab-title-2", 12.0)?;
        wait_tab_bar_height(&mut app, "id:editor-tabs", 34.0)?;
        assert_small_title_readable(
            &app,
            "id:tab-title-0",
            "id:editor-tab-0",
            280.0,
            "Chinese primary",
        )?;
        assert_small_title_readable(
            &app,
            "id:split-tab-title-3",
            "id:split-editor-tab-3",
            280.0,
            "Chinese split",
        )?;

        // Russian UI locale with a long Russian filename remains aligned, and
        // the preference toggles back to the standard label metrics live.
        app.press("Lang Ru")?;
        wait_close_name(&mut app, "id:close-tab-0", "Закрыть вкладку")?;
        wait_tab_font(&mut app, "id:tab-title-0", 12.0)?;
        wait_tab_font(&mut app, "id:split-tab-title-2", 12.0)?;
        wait_tab_bar_height(&mut app, "id:editor-tabs", 34.0)?;
        assert_small_title_readable(
            &app,
            "id:tab-title-0",
            "id:editor-tab-0",
            280.0,
            "Russian primary",
        )?;
        app.press("Small Off")?;
        app.wait_for("layout 0 Top Squeeze")?;
        wait_tab_font(&mut app, "id:tab-title-0", 13.5)?;
        wait_tab_bar_height(&mut app, "id:editor-tabs", 40.0)?;
        app.press("Small On")?;
        app.wait_for("layout 1 Top Squeeze")?;
        wait_tab_font(&mut app, "id:tab-title-0", 12.0)?;
        wait_tab_bar_height(&mut app, "id:editor-tabs", 34.0)?;

        // Every visible tab position keeps the compact label metrics and row.
        for position in ["Bottom", "Left", "Right", "Top"] {
            app.press(&format!("Pos {position}"))?;
            let expected_layout = if matches!(position, "Left" | "Right") {
                "Scroll"
            } else {
                "Squeeze"
            };
            app.wait_for(&format!("layout 1 {position} {expected_layout}"))?;
            let position_name = position;
            app.wait_until(
                &format!("{position} tab bar placement"),
                std::time::Duration::from_secs(2),
                move |screen| {
                    let Some(bar) = screen.layout("id:editor-tabs").ok().flatten() else {
                        return false;
                    };
                    let Some(editor) = screen.layout("id:workspace-editor").ok().flatten() else {
                        return false;
                    };
                    match position_name {
                        "Top" => bar.bounds.bottom().0 <= editor.bounds.top().0 + 1.0,
                        "Bottom" => editor.bounds.bottom().0 <= bar.bounds.top().0 + 1.0,
                        "Left" => bar.bounds.right().0 <= editor.bounds.left().0 + 1.0,
                        "Right" => editor.bounds.right().0 <= bar.bounds.left().0 + 1.0,
                        _ => false,
                    }
                },
            )?;
            wait_tab_font(&mut app, "id:tab-title-0", 12.0)?;
            wait_tab_font(&mut app, "id:split-tab-title-2", 12.0)?;
            let item = bounds_of(&app, "id:editor-tab-0")?;
            assert!(
                (item.size.height.0 - 33.0).abs() <= 0.75,
                "{position} tab item height: {item:?}"
            );
            let close = bounds_of(&app, "id:close-tab-0")?;
            assert!(
                (close.size.width.0 - 16.0).abs() <= 0.5,
                "{position} close width: {close:?}"
            );
            assert!((tab_center_y(close) - tab_center_y(item)).abs() <= 1.5);
            let max_title = if matches!(position, "Left" | "Right") {
                assert_vertical_tab_column(&mut app, &position.to_lowercase())?;
                128.0
            } else {
                wait_tab_bar_height(&mut app, "id:editor-tabs", 34.0)?;
                wait_tab_bar_height(&mut app, "id:split-editor-tabs", 34.0)?;
                280.0
            };
            assert_small_title_readable(
                &app,
                "id:tab-title-0",
                "id:editor-tab-0",
                max_title,
                position,
            )?;
            assert_small_title_readable(
                &app,
                "id:split-tab-title-2",
                "id:split-editor-tab-2",
                max_title,
                &format!("split {position}"),
            )?;
        }

        // Hidden tab bars drop the visual controls but keep the stored choice
        // when the bar returns.
        app.press("Pos None")?;
        app.wait_for("layout 1 None Squeeze")?;
        app.wait_for_gone("id:editor-tabs", std::time::Duration::from_secs(1))?;
        app.wait_for_gone("id:split-editor-tabs", std::time::Duration::from_secs(1))?;
        app.press("Pos Top")?;
        app.wait_for("layout 1 Top Squeeze")?;
        app.wait_for("id:editor-tabs")?;
        wait_tab_font(&mut app, "id:tab-title-0", 12.0)?;
        wait_tab_bar_height(&mut app, "id:editor-tabs", 34.0)?;
        Ok(())
    }

    fn orientation_content_signature(text: &str) -> u64 {
        text.bytes().fold(1469598103934665603u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(1099511628211)
        })
    }

    fn orientation_snapshot() -> String {
        let mut parts = vec![format!("focus={}", store::focused_group().index())];
        for id in [GroupId::PRIMARY, GroupId::SPLIT] {
            let content = store::pane_content(id);
            let cursor = store::pane_cursor(id);
            let api = crate::plugins::EditorTarget::from_group(id).api();
            let (selection, scroll, value) = match api {
                Some((_, api)) => {
                    let selection = api
                        .selections()
                        .last()
                        .map(|s| format!("({},{})", s.head.line, s.head.column))
                        .unwrap_or_else(|| "none".into());
                    let offset = api.scroll_offset();
                    let scroll = format!(
                        "({},{})",
                        offset.x.0.round() as i32,
                        offset.y.0.round() as i32
                    );
                    (
                        selection,
                        scroll,
                        orientation_content_signature(&api.value()),
                    )
                }
                None => ("none".into(), "none".into(), 0),
            };
            parts.push(format!(
                "g{}[content={} cursor=({},{}) selection={} scroll={} value={}]",
                id.index(),
                orientation_content_signature(&content),
                cursor.0,
                cursor.1,
                selection,
                scroll,
                value
            ));
        }
        parts.join(" ")
    }

    fn orientation_shape(node: &store::LayoutNode) -> String {
        match node {
            store::LayoutNode::Leaf(id) => id.index().to_string(),
            store::LayoutNode::Branch { axis, children } => {
                let tag = match axis {
                    store::SplitAxis::Horizontal => "H",
                    store::SplitAxis::Vertical => "V",
                };
                let parts: Vec<_> = children.iter().map(orientation_shape).collect();
                format!("{tag}({})", parts.join(","))
            }
        }
    }

    #[component]
    fn OrientationPanes() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        plugins::initialize();
        store::seed_plugin_editor_arkts(&"alpha line\n".repeat(80));
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        let revision = signal(0usize);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(crate::controls::secondary_button(
                        "Scroll Primary",
                        move || {
                            if let Some((_, api)) =
                                crate::plugins::EditorTarget::from_group(GroupId::PRIMARY).api()
                            {
                                api.set_scroll_offset(point(px(0.), px(120.)));
                            }
                            revision.update(|n| *n += 1);
                        },
                    ))
                    .child(crate::controls::secondary_button(
                        "Prepare Split View",
                        move || {
                            if let Some((_, api)) =
                                crate::plugins::EditorTarget::from_group(GroupId::SPLIT).api()
                            {
                                api.focus();
                                api.set_selections(vec![nsh_base::editor::EditorSelection::caret(
                                    nsh_base::editor::EditorPosition::new(2, 3),
                                )]);
                                api.set_scroll_offset(point(px(0.), px(240.)));
                            }
                            revision.update(|n| *n += 1);
                        },
                    ))
                    .child(crate::controls::secondary_button(
                        "Focus Primary",
                        move || {
                            store::focus_group(GroupId::PRIMARY);
                            crate::plugins::EditorTarget::from_group(GroupId::PRIMARY)
                                .focus_source();
                            revision.update(|n| *n += 1);
                        },
                    ))
                    .child(
                        crate::controls::secondary_button("Refresh Snapshot", move || {
                            revision.update(|n| *n += 1);
                        })
                        .focusable(false),
                    ),
            )
            .child(text(move || {
                let _ = revision.get();
                format!("Snapshot {}", orientation_snapshot())
            }))
            .child(text(|| {
                format!("Shape {}", orientation_shape(&store::layout_shape()))
            }))
            .child(text(|| {
                format!("Focus Group {}", store::focused_group().index())
            }))
            .child(text(|| {
                format!("Group Count {}", store::editor_group_count())
            }))
            .child(crate::editor::editor_pane())
    }

    fn orientation_app() -> Result<Headless, String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<OrientationPanes>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1200.), px(800.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:workspace-editor")?;
        app.wait_for("Shape 0")?;
        Ok(app)
    }

    fn orientation_bounds(app: &Headless, id: &str) -> Result<Bounds<Points>, String> {
        app.screen()
            .layout(id)?
            .map(|layout| layout.bounds)
            .ok_or_else(|| format!("missing layout for {id}"))
    }

    #[test]
    fn orientation_toggle_rotates_two_group_split_and_preserves_editor_state() -> Result<(), String>
    {
        let mut app = orientation_app()?;
        app.press("Split Right")?;
        app.wait_for("id:split-editor")?;
        app.wait_for("Shape H(0,1)")?;
        app.wait_for("Group Count 2")?;
        app.press("Scroll Primary")?;
        app.wait_for(r"text:/Snapshot .*g0\[.*scroll=\(0,120\)/")?;
        app.press("Prepare Split View")?;
        app.wait_for(
            r"text:/Snapshot focus=1 .*g0\[.*scroll=\(0,120\).*\] g1\[.*cursor=\(2,3\) selection=\(2,3\).*scroll=\(0,240\).*\]/",
        )?;

        let before = app
            .screen()
            .texts()
            .into_iter()
            .find(|text| text.starts_with("Snapshot "))
            .expect("editor orientation snapshot")
            .to_owned();
        assert!(before.contains("focus=1"), "{before}");
        assert!(before.contains("scroll=(0,120)"), "{before}");
        assert!(before.contains("selection=(2,3)"), "{before}");
        assert!(before.contains("scroll=(0,240)"), "{before}");
        let primary = orientation_bounds(&app, "id:workspace-editor")?;
        let split = orientation_bounds(&app, "id:split-editor")?;
        assert!(primary.right() <= split.left());

        app.press_key("ctrl+alt+\\")?;
        app.wait_for("Shape V(0,1)")?;
        app.wait_for("Group Count 2")?;
        let primary = orientation_bounds(&app, "id:workspace-editor")?;
        let split = orientation_bounds(&app, "id:split-editor")?;
        assert!(primary.bottom() <= split.top());
        assert!(primary.size.width > px(0.) && split.size.width > px(0.));
        app.press("Refresh Snapshot")?;
        app.wait_for(
            r"text:/Snapshot focus=1 .*g0\[.*scroll=\(0,120\).*\] g1\[.*selection=\(2,3\).*scroll=\(0,240\).*\]/",
        )?;
        let after = app
            .screen()
            .texts()
            .into_iter()
            .find(|text| text.starts_with("Snapshot "))
            .expect("editor orientation snapshot after toggle")
            .to_owned();
        assert_eq!(after, before);

        // The focused split editor keeps keyboard focus and independent caret
        // after the split tree is rendered along the new axis.
        app.press_key("right")?;
        app.wait_for(r"text:/Snapshot .*g1\[.*selection=\(2,4\)/")?;
        app.press_key("ctrl+alt+\\")?;
        app.wait_for("Shape H(0,1)")?;
        assert_eq!(
            app.screen()
                .texts()
                .iter()
                .filter(|text| text.starts_with("Shape "))
                .count(),
            1
        );
        Ok(())
    }

    #[test]
    fn orientation_toggle_rotates_only_the_current_nested_split_layer() -> Result<(), String> {
        let mut app = orientation_app()?;
        app.press("Split Right")?;
        app.wait_for("id:split-editor")?;
        app.wait_for("Shape H(0,1)")?;
        app.press("id:split-editor.split_down.action")?;
        app.wait_for("id:pane2-editor")?;
        app.wait_for("Shape H(0,V(1,2))")?;
        app.wait_for("Focus Group 2")?;
        app.wait_for("Group Count 3")?;

        // The focused leaf lives in the nested vertical layer; toggling
        // rotates that layer only and leaves the horizontal root in place.
        app.press_key("ctrl+alt+\\")?;
        app.wait_for("Shape H(0,H(1,2))")?;
        app.wait_for("Group Count 3")?;
        let primary = orientation_bounds(&app, "id:workspace-editor")?;
        let top_or_left = orientation_bounds(&app, "id:split-editor")?;
        let bottom_or_right = orientation_bounds(&app, "id:pane2-editor")?;
        assert!(primary.right() <= top_or_left.left());
        assert!(top_or_left.right() <= bottom_or_right.left() + px(1.));
        assert!((top_or_left.top().0 - bottom_or_right.top().0).abs() <= 1.0);

        app.press_key("ctrl+alt+\\")?;
        app.wait_for("Shape H(0,V(1,2))")?;
        let top = orientation_bounds(&app, "id:split-editor")?;
        let bottom = orientation_bounds(&app, "id:pane2-editor")?;
        assert!(top.bottom() <= bottom.top());

        // Focusing the primary leaf rotates the root layer only; the inner
        // branch stays vertical and all three groups keep their content.
        app.press("Focus Primary")?;
        app.wait_for("Focus Group 0")?;
        app.press_key("ctrl+alt+\\")?;
        app.wait_for("Shape V(0,V(1,2))")?;
        app.wait_for("Group Count 3")?;
        let primary = orientation_bounds(&app, "id:workspace-editor")?;
        let inner_top = orientation_bounds(&app, "id:split-editor")?;
        let inner_bottom = orientation_bounds(&app, "id:pane2-editor")?;
        assert!(primary.bottom() <= inner_top.top());
        assert!(inner_top.bottom() <= inner_bottom.top());
        assert!(inner_top.right() <= inner_bottom.right() + px(1.));

        app.press_key("ctrl+alt+\\")?;
        app.wait_for("Shape H(0,V(1,2))")?;
        app.wait_for("Group Count 3")?;
        Ok(())
    }

    #[test]
    fn tab_menu_unsplit_closes_one_group_and_unsplit_all_restores_single() -> Result<(), String> {
        let mut app = orientation_app()?;
        app.right_click("id:editor-tab-0")?;
        app.wait_for("Unsplit")?;
        assert!(!app.screen().enabled("Unsplit")?);
        assert!(!app.screen().enabled("Unsplit All")?);
        app.press_key("escape")?;

        app.press("Split Right")?;
        app.wait_for("id:split-editor")?;
        app.press("id:split-editor.split_right.action")?;
        app.wait_for("id:pane2-editor")?;
        app.wait_for("Group Count 3")?;
        app.press("Focus Primary")?;
        app.wait_for("Focus Group 0")?;

        app.right_click("id:editor-tab-0")?;
        app.wait_for("Unsplit")?;
        assert!(app.screen().enabled("Unsplit")?);
        assert!(app.screen().enabled("Unsplit All")?);
        app.press("Unsplit")?;
        app.wait_for("Group Count 2")?;
        app.wait_for("Focus Group 0")?;

        app.right_click("id:editor-tab-0")?;
        app.wait_for("Unsplit All")?;
        app.press("Unsplit All")?;
        app.wait_for("Group Count 1")?;
        Ok(())
    }

    #[test]
    fn tab_menu_orientation_is_disabled_without_split_and_toggles_current_layer()
    -> Result<(), String> {
        let mut app = orientation_app()?;
        app.right_click("id:editor-tab-0")?;
        app.wait_for("Change Splitter Orientation")?;
        assert!(!app.screen().enabled("Change Splitter Orientation")?);
        app.press_key("escape")?;
        app.press("Split Right")?;
        app.wait_for("id:split-editor")?;
        app.wait_for("Shape H(0,1)")?;
        app.right_click("id:split-editor-tab-0")?;
        app.wait_for("Change Splitter Orientation")?;
        assert!(app.screen().enabled("Change Splitter Orientation")?);
        app.press("Change Splitter Orientation")?;
        app.wait_for("Shape V(0,1)")?;
        app.wait_for("Group Count 2")?;
        app.right_click("id:split-editor-tab-0")?;
        app.press("Change Splitter Orientation")?;
        app.wait_for("Shape H(0,1)")?;
        app.wait_for("Group Count 2")?;
        Ok(())
    }
}
