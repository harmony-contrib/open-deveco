//! A tab belongs to a physical editor group. A drop targets the group
//! under the pointer, regardless of which editor last had keyboard focus.
use crate::{
    controls::{self, hint_tooltip, lucide_icon, with_context_menu},
    i18n::tr,
    icons::Lucide,
    plugins::{self, Target},
    store::{self, SplitDirection},
};
use nsh_base::theme;
use nsh_core::{LineHeight, prelude::*};
use open_deveco_core::model::TabsLayout;

#[derive(Clone, Copy)]
struct Tab {
    index: usize,
    split: bool,
}

impl Tab {
    fn activate(self) {
        store::focus_group(self.split);
        super::activate_file(self.index);
    }

    fn close(self) {
        store::focus_group(self.split);
        store::close_tab(self.index);
    }

    fn drop_at(self, event: &DragEvent) {
        if let Some(id) = super::compare::dragging(&event.value) {
            super::compare::drop_on_group(id, self.split);
            return;
        }
        let Some(&source) = event.value.downcast_ref::<Tab>() else {
            return;
        };
        if self.index == source.index && self.split == source.split {
            return;
        }
        let before = if event.position.x < event.size.width * 0.5 {
            Some(self.index)
        } else {
            let tabs = store::group_tabs(self.split);
            let Some(pos) = tabs.iter().position(|&i| i == self.index) else {
                return;
            };
            tabs.get(pos + 1).copied()
        };
        if self.split != source.split || before != Some(source.index) {
            store::move_tab(source.index, source.split, self.split, before);
        }
    }
}

fn accepts(value: &DragValue) -> bool {
    value.downcast_ref::<Tab>().is_some() || super::compare::dragging(value).is_some()
}

fn tab_item(tab: Tab, max_title: Memo<f32>) -> impl IntoElement {
    let Tab { index, split } = tab;
    let prefix = if split { "split-" } else { "" };
    let active =
        computed(move || !super::covered(split) && store::pane_file_index(split) == Some(index));
    let hovered = signal(false);
    let drop_before = signal(None::<bool>);
    let anchor = element_ref();
    effect(move || {
        if active.get() {
            anchor.reveal(Default::default());
        }
    });
    let dirty = computed(move || store::is_tab_dirty(index));
    let dot = move || dirty.get() && !hovered.get();
    let title = computed(move || store::tab_title(index));
    let language = computed(move || store::tab_language(index));
    let file_icon = when(
        || store::editor_pref(|p| p.editor_options.editor_tabs.icons),
        move || {
            dynamic(move || {
                plugins::file_icon(move || store::tab_label(index), language.get(), None)
            })
        },
    );
    let item = view()
        .element_ref(&anchor)
        .on_mouse_enter(move |_: &nsh_core::MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &nsh_core::MouseEvent| hovered.set(false))
        .on_mouse_up(move |e: &nsh_core::MouseEvent| match e.button {
            Some(nsh_core::MouseButton::Middle) => tab.close(),
            Some(nsh_core::MouseButton::Right) => store::focus_group(split),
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
        .h(px(40.))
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
        .child(
            view()
                .test_id(&format!("{prefix}editor-tab-{index}"))
                .role(AccessibilityRole::Tab)
                .accessible(true)
                .label(move || title.get())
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
                        store::keep_tab(split, index);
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
                        .child(text(move || title.get()).text_color(|| theme().popover_foreground)),
                )
                .h_full()
                .flex_row()
                .gap_1p5()
                .pl_2p5()
                .pr_1p5()
                .child(when(
                    move || store::is_tab_pinned(index),
                    || lucide_icon(Lucide::Pin, 11., || color(theme().ring)),
                ))
                .child(file_icon)
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .items_center()
                .justify_center()
                .child(
                    text(move || title.get())
                        .style_when(move || store::preview_tab(split, index), |s| s.italic())
                        .max_w(move || px(max_title.get()))
                        .truncate()
                        .text_size(px(13.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || {
                            if active.get() {
                                theme().foreground
                            } else {
                                theme().muted_foreground
                            }
                        }),
                ),
        )
        .child(
            nsh_base::button()
                .test_id(&format!("{prefix}close-tab-{index}"))
                .accessibility_label(move || {
                    SharedString::from(format!("{} {}", tr("editor.close_tab")(), title.get()))
                })
                .tooltip(controls::hint_tooltip_with_shortcut("editor.close_tab"))
                .style_when(
                    move || !active.get() && !hovered.get() && !dirty.get(),
                    |s| s.opacity(0.),
                )
                .on_press(move || tab.close())
                .w(px(18.))
                .h(px(18.))
                .focus_visible(|s| s.opacity(1.).outline(px(2.)).outline_color(|| theme().ring))
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .hover(|s| s.bg(|| theme().secondary))
                .child(when(dot, move || {
                    view()
                        .test_id(if split {
                            "split-tab-unsaved"
                        } else {
                            "tab-unsaved"
                        })
                        .accessible(true)
                        .label(tr("editor.unsaved"))
                        .w(px(7.))
                        .h(px(7.))
                        .rounded_full()
                        .bg(|| theme().ring)
                }))
                .child(when(
                    move || !dot(),
                    || lucide_icon(Lucide::X, 12., || color(theme().muted_foreground)),
                )),
        )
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
    let mut items = super::tab_menu::tab_context_menu_items(index, split);
    items.push(plugins::menu_items("editorTab.context", Target::Tab(index)));
    with_context_menu(item, items)
}

fn split_button(icon: Lucide, key: &'static str, direction: SplitDirection) -> impl IntoElement {
    let over = signal(false);
    view()
        .test_id(key)
        .can_drop(accepts)
        .on_drag_enter(move |_: &DragEvent| over.set(true))
        .on_drag_leave(move |_: &DragEvent| over.set(false))
        .on_drop(move |e: &DragEvent| {
            over.set(false);
            if let Some(id) = super::compare::dragging(&e.value) {
                super::compare::drop_on_split(id, direction);
                return;
            }
            let Some(source) = e.value.downcast_ref::<Tab>() else {
                return;
            };
            store::focus_group(source.split);
            store::split_tab(source.index, direction);
            // Keep the last tab in both groups so neither group is empty.
            if !source.split
                && store::group_tabs(false).len() > 1
                && store::group_tabs(true).contains(&source.index)
            {
                store::move_tab(source.index, false, true, None);
            }
        })
        .child(controls::command_button(
            icon,
            key,
            move || over.get() || store::split_mode() == Some(direction),
            move || {
                if super::compare::visible(false) || super::compare::focused() {
                    super::compare::split_active(direction);
                } else if let Some(index) = store::pane_file_index(false) {
                    store::focus_group(false);
                    store::split_tab(index, direction);
                }
            },
        ))
}

pub(super) fn tab_bar(split: bool) -> impl IntoElement {
    let tabs = computed(move || store::group_tabs(split));
    let layout = computed(|| store::editor_pref(|p| p.editor_options.editor_tabs.layout));
    let room = signal(0f32);
    let height = signal(40f32);
    let max_title = computed(move || {
        let label = match layout.get() {
            TabsLayout::Scroll => 280.,
            TabsLayout::Squeeze => room.get() / tabs.with(Vec::len).max(1) as f32 - 82.,
            TabsLayout::MultipleRows => room.get() - 82.,
        };
        label.clamp(24., 280.)
    });
    let strip = dynamic(move || {
        let multiline = layout.get() == TabsLayout::MultipleRows;
        let list = view()
            .role(AccessibilityRole::Tablist)
            .when(multiline, |v| {
                v.flex_wrap()
                    .w_full()
                    .on_layout(move |b: &Bounds<Points>| height.set(b.size.height.0))
            })
            .flex_row()
            .items_center()
            .child(each(
                move || tabs.get(),
                |idx| *idx,
                move |item, _| {
                    tab_item(
                        Tab {
                            index: item.get_untracked(),
                            split,
                        },
                        max_title,
                    )
                },
            ))
            .child(plugins::vcs::diff_tabs::strip(split))
            .child(crate::windows::resources::string_tabs::strip(split))
            .child(super::compare::strip(split));
        let strip = if multiline {
            scroll()
        } else {
            scroll().horizontal()
        };
        strip
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .on_layout(move |b: &Bounds<Points>| room.set(b.size.width.0))
            .child(list)
    });
    view()
        .test_id(if split {
            "split-editor-tabs"
        } else {
            "editor-tabs"
        })
        .h(move || {
            px(if layout.get() == TabsLayout::MultipleRows {
                height.get().clamp(40., 120.)
            } else {
                40.
            })
        })
        .w_full()
        .min_w(px(0.))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .justify_between()
        .bg(|| theme().sidebar)
        .border_b_1()
        .border_color(|| theme().border)
        .can_drop(accepts)
        .on_drop(move |e: &DragEvent| {
            if let Some(id) = super::compare::dragging(&e.value) {
                super::compare::drop_on_group(id, split);
            } else if let Some(source) = e.value.downcast_ref::<Tab>() {
                store::move_tab(source.index, source.split, split, None);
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
                                controls::context_menu_action(
                                    (Some(index) == store::pane_file_index(split))
                                        .then_some(Lucide::Check),
                                    store::tab_title(index),
                                    None,
                                    || false,
                                    move || Tab { index, split }.activate(),
                                )
                                .into_element()
                            })
                            .collect::<Vec<_>>()
                    }),
                )
            },
        ))
        .child(when(
            move || store::pane_file_index(split).is_some() || super::compare::has_tabs(split),
            move || {
                let tools = view().px_1p5().flex_row().items_center().gap_1();
                if split {
                    tools.child(controls::command_button(
                        Lucide::X,
                        "editor.close_split",
                        || false,
                        store::close_split,
                    ))
                } else {
                    tools
                        .child(split_button(
                            Lucide::Columns2,
                            "editor.split_right",
                            SplitDirection::Right,
                        ))
                        .child(split_button(
                            Lucide::Rows2,
                            "editor.split_down",
                            SplitDirection::Down,
                        ))
                }
            },
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::{geometry::point, platform::Os};
    use nsh_testing::Headless;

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
            app.press("Close Split")?;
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
}
