//! Bottom dock for interactive Ghostty terminals.
mod grid;
mod links;
mod session;

use std::{rc::Rc, sync::Arc};

use nsh_base::theme;
use nsh_core::{LineHeight, prelude::*};
use nsh_ghostty::{GhosttyTerminal, GhosttyTerminalApi};
use open_deveco_core::TerminalService;

use crate::{
    controls::{
        GroupedTab, field_frame, grouped_tabs, icon_button, inline_input, lucide_icon, menu_action,
        menu_divider, with_context_menu,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store::{
        self,
        terminal::{self, Direction, Tab},
    },
};

type Surface = ComponentRef<GhosttyTerminal>;

#[derive(Clone, Copy)]
struct Dock {
    target: Signal<Option<Surface>>,
    searching: Signal<bool>,
    focus: Signal<bool>,
    selection_rev: Signal<u64>,
}

impl Dock {
    fn api(self) -> Option<Rc<GhosttyTerminalApi>> {
        self.target.get_untracked()?.api()
    }

    fn has_target(self) -> bool {
        self.target.get().is_some()
    }

    fn has_selection(self) -> bool {
        self.selection_rev.get();
        self.target
            .get()
            .and_then(|surface| surface.api::<GhosttyTerminalApi>())
            .is_some_and(|api| !api.selection_text().is_empty())
    }

    fn refresh_selection(self) {
        self.selection_rev.update(|r| *r = r.wrapping_add(1));
    }

    fn copy(self) {
        if let Some(api) = self.api() {
            let selection = api.selection_text();
            if !selection.is_empty() {
                drop(set_clipboard_text(selection));
            }
        }
    }

    fn paste(self) {
        let Some(target) = self.target.get_untracked() else {
            return;
        };
        spawn(async move {
            let text = clipboard_text().await;
            if let Some(api) = target.api::<GhosttyTerminalApi>() {
                api.paste(text);
                api.focus();
            }
        });
    }

    fn select_all(self) {
        if let Some(api) = self.api() {
            api.select_all();
            self.refresh_selection();
        }
    }

    fn clear_scrollback(self) {
        if let Some(api) = self.api() {
            api.clear_scrollback();
            api.focus();
            self.refresh_selection();
        }
    }

    fn finish_search(self) {
        self.searching.set(false);
        if let Some(api) = self.api() {
            api.clear_search();
            api.focus();
        }
    }
}

pub fn terminal_panel() -> impl IntoElement {
    when(
        crate::companion::terminal_unavailable,
        crate::companion::guide,
    )
    .otherwise(|| dock(app_services().terminal))
}

fn dock(service: Arc<dyn TerminalService>) -> impl IntoElement {
    let dock = Dock {
        target: signal(None),
        searching: signal(false),
        focus: signal(false),
        selection_rev: signal(0),
    };
    let panel = element_ref();
    panel.on_focus_in(move || dock.focus.set(true));
    panel.on_focus_out(move || dock.focus.set(false));
    let visible = computed(terminal::visible);
    let root = computed(store::current_project_root);
    effect(move || {
        if terminal::active().is_none() {
            dock.target.set(None);
            dock.searching.set(false);
        }
    });
    effect(move || {
        root.get();
        if visible.get() && untracked(|| terminal::active().is_none()) {
            untracked(terminal::new_session);
        }
    });
    cleanup(|| untracked(terminal::reset));

    view()
        .test_id("terminal-dock")
        .element_ref(&panel)
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().background)
        .style_when(move || !visible.get(), |s| s.hidden())
        .child(toolbar(dock, service.clone()))
        .child(when(
            move || visible.get() && dock.searching.get(),
            move || find_bar(dock),
        ))
        .child(grid::grid(dock, service))
}

fn session_tab(tab: Tab, dock: Dock) -> impl IntoElement {
    let id = tab.id;
    let selected = computed(move || terminal::active() == Some(id));
    let anchor = element_ref();
    effect(move || {
        if selected.get() {
            anchor.reveal(Default::default());
        }
    });
    let label = move || terminal::label(id);
    let full_path = tab
        .device
        .clone()
        .unwrap_or_else(|| tab.cwd.display().to_string());
    let renaming = signal(false);
    let rename = move || {
        terminal::select(id);
        renaming.set(true);
    };
    let tab_view = view()
        .element_ref(&anchor)
        .relative()
        .h(px(40.))
        .pl_3()
        .pr_1p5()
        .flex_row()
        .items_center()
        .gap_1()
        .hover(|s| s.bg(|| theme().accent))
        .child(
            view()
                .role(AccessibilityRole::Button)
                .accessible(true)
                .label(label)
                .focusable(true)
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .test_id(&format!("terminal-tab-{id}"))
                .accessibility_state(move || AccessibilityState {
                    selected: selected.get(),
                    ..Default::default()
                })
                .on_press(move |ev: &PressEvent| {
                    if ev.clicks == 2 {
                        rename();
                        return;
                    }
                    if selected.get_untracked() {
                        if let Some(api) = dock.api() {
                            api.focus();
                        }
                    } else {
                        terminal::select(id);
                    }
                })
                .h_full()
                .items_center()
                .justify_center()
                .tooltip(crate::controls::hint_tooltip(SharedString::from(full_path)))
                .child(
                    text(label)
                        .max_w(px(140.))
                        .truncate()
                        .text_size(px(13.))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || {
                            if selected.get() {
                                theme().foreground
                            } else {
                                theme().muted_foreground
                            }
                        }),
                ),
        )
        .child(
            action(Lucide::X, "terminal.close", move || terminal::close(id))
                .test_id(&format!("terminal-close-{id}"))
                .w(px(18.))
                .h(px(18.)),
        )
        .child(when(
            move || renaming.get(),
            move || {
                let field = element_ref();
                let title = untracked(label);
                let end = title.encode_utf16().count() as u32;
                field.on_focus_in(move || field.set_selection(0, end));
                nsh_base::popover()
                    .default_open(true)
                    .anchor(anchor)
                    .placement(Placement::Top)
                    .on_close(move || renaming.set(false))
                    .popup_style(|s| {
                        s.p_2()
                            .rounded_md()
                            .bg(|| theme().popover)
                            .border_1()
                            .border_color(|| theme().border)
                            .shadow_md()
                    })
                    .trigger(view().absolute().w(px(1.)).h(px(1.)))
                    .child(
                        view()
                            .flex_col()
                            .gap_1()
                            .w(px(210.))
                            .child(
                                text(tr("terminal.session_name"))
                                    .text_size(px(12.))
                                    .text_color(|| theme().popover_foreground),
                            )
                            .child(
                                field_frame().child(
                                    inline_input()
                                        .test_id("terminal-rename")
                                        .element_ref(&field)
                                        .flex_1()
                                        .default_value(title)
                                        .auto_focus(true)
                                        .on_submit(move |v: &str| {
                                            terminal::rename(id, v);
                                            renaming.set(false);
                                            if let Some(api) = dock.api() {
                                                api.focus();
                                            }
                                        }),
                                ),
                            ),
                    )
            },
        ))
        .child(when(
            move || selected.get(),
            move || {
                view()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(3.))
                    .rounded(px(2.))
                    .bg(move || {
                        if dock.focus.get() {
                            theme().ring
                        } else {
                            theme().input
                        }
                    })
            },
        ));
    with_context_menu(
        tab_view,
        [
            menu_action(tr("terminal.new"), terminal::new_session).into_element(),
            menu_action(tr("terminal.rename"), rename).into_element(),
            menu_action(tr("terminal.split_right"), move || {
                terminal::select(id);
                terminal::split(Direction::Right);
            })
            .into_element(),
            menu_action(tr("terminal.split_down"), move || {
                terminal::select(id);
                terminal::split(Direction::Down);
            })
            .into_element(),
            menu_action(tr("explorer.restart_terminal"), move || {
                terminal::select(id);
                terminal::restart();
            })
            .into_element(),
            menu_divider().into_element(),
            menu_action(tr("terminal.close"), move || terminal::close(id)).into_element(),
        ],
    )
}

fn action(
    icon: Lucide,
    label: &'static str,
    press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    icon_button(icon, tr(label), || false, press).flex_shrink_0()
}

fn dropdown(icon: Lucide, label: &'static str, items: Vec<AnyElement>) -> nsh_base::MenuElement {
    crate::controls::icon_menu(icon, label, 26.).children(items)
}

fn presets(service: &dyn TerminalService) -> impl IntoElement + use<> {
    let mut items = Vec::new();
    for shell in service.shells() {
        let label = shell
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        items.push(menu_action(label, move || terminal::open_shell(shell.clone())).into_element());
    }
    items.push(menu_divider().into_element());
    items.push(
        menu_action(tr("terminal.hdc"), terminal::open_device)
            .disabled(|| store::selected_device_id().is_none())
            .into_element(),
    );
    items.push(
        menu_action(tr("settings.title"), || {
            store::select_settings_page(store::SettingsPage::Terminal)
        })
        .into_element(),
    );
    dropdown(Lucide::ChevronDown, "terminal.presets", items)
}

fn options(dock: Dock) -> impl IntoElement {
    let no_target = move || !dock.has_target();
    dropdown(
        Lucide::EllipsisVertical,
        "terminal.options",
        vec![
            menu_action(tr("terminal.split_right"), || {
                terminal::split(Direction::Right)
            })
            .disabled(no_target)
            .into_element(),
            menu_action(tr("terminal.split_down"), || {
                terminal::split(Direction::Down)
            })
            .disabled(no_target)
            .into_element(),
            menu_action(tr("terminal.close_pane"), terminal::close_pane)
                .disabled(no_target)
                .into_element(),
            menu_divider().into_element(),
            menu_action(tr("terminal.find"), move || dock.searching.set(true))
                .disabled(no_target)
                .into_element(),
            menu_action(tr("terminal.copy"), move || dock.copy())
                .test_id("terminal-options-copy")
                .disabled(move || !dock.has_selection())
                .into_element(),
            menu_action(tr("terminal.paste"), move || dock.paste())
                .disabled(no_target)
                .into_element(),
            menu_action(tr("terminal.select_all"), move || dock.select_all())
                .disabled(no_target)
                .into_element(),
            menu_divider().into_element(),
            menu_action(tr("terminal.bottom"), move || {
                if let Some(api) = dock.api() {
                    api.scroll_to_bottom();
                    api.focus();
                }
            })
            .disabled(no_target)
            .into_element(),
            menu_action(tr("terminal.clear"), move || dock.clear_scrollback())
                .disabled(no_target)
                .into_element(),
            menu_divider().into_element(),
            menu_action(tr("explorer.restart_terminal"), terminal::restart)
                .disabled(no_target)
                .into_element(),
            menu_action(
                move || {
                    nsh_core::t!(if store::bottom_panel_maximized() {
                        "terminal.restore"
                    } else {
                        "terminal.maximize"
                    })
                },
                store::toggle_bottom_maximize,
            )
            .into_element(),
        ],
    )
    .on_open_change(move |event: &nsh_base::MenuEvent| {
        if let nsh_base::MenuEvent::OpenChange(true, _) = event {
            dock.refresh_selection();
        }
    })
}

fn grouped_toolbar_tabs() -> impl IntoElement {
    grouped_tabs(
        "terminal",
        move || match terminal::active() {
            Some(id) => SharedString::from(terminal::label(id)),
            None => tr("tabs.terminal")(),
        },
        move || {
            terminal::tabs()
                .into_iter()
                .map(|tab| {
                    let id = tab.id;
                    GroupedTab {
                        key: id.to_string().into(),
                        label: terminal::label(id).into(),
                        selected: terminal::active() == Some(id),
                        pinned: false,
                        closable: true,
                        select: Rc::new(move || terminal::select(id)),
                        close: Some(Rc::new(move || terminal::close(id))),
                    }
                })
                .collect()
        },
    )
}

fn toolbar(dock: Dock, service: Arc<dyn TerminalService>) -> impl IntoElement {
    let grouped =
        || store::dock::tabs_grouped(store::dock::Tool::Bottom(crate::store::BottomTab::Terminal));
    super::tool_header()
        // The double-click handler on the heading is pointer-only. Tab
        // should reach the first session, not an inert container.
        .focusable(false)
        .h(px(40.))
        .child(super::panel_title(crate::store::BottomTab::Terminal).pr_4())
        .child(when(grouped, grouped_toolbar_tabs).otherwise(move || {
            scroll()
                .horizontal()
                .min_w(px(0.))
                .max_w(relative(0.62))
                .h_full()
                .child(view().flex_row().items_center().child(each(
                    terminal::tabs,
                    |tab| tab.id,
                    move |item, _| session_tab(item.get_untracked(), dock),
                )))
        }))
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_shrink_0()
                .child(
                    action(Lucide::Plus, "terminal.new", terminal::new_session)
                        .test_id("terminal-new"),
                )
                .child(when(
                    move || terminal::active().is_some(),
                    move || presets(service.as_ref()),
                )),
        )
        .child(view().flex_1())
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_shrink_0()
                .child(
                    action(Lucide::Search, "terminal.find", move || {
                        dock.searching.set(true)
                    })
                    .disabled(move || !dock.has_target())
                    .test_id("terminal-find"),
                )
                .child(
                    action(Lucide::Eraser, "terminal.clear", move || {
                        dock.clear_scrollback()
                    })
                    .disabled(move || !dock.has_target()),
                )
                .child(options(dock))
                .child(
                    action(Lucide::Minus, "terminal.hide", store::toggle_bottom_panel)
                        .test_id("terminal-hide"),
                ),
        )
}

fn find_bar(dock: Dock) -> impl IntoElement {
    let field = element_ref();
    crate::controls::viewport::reveal_field(field);
    let editing = signal(false);
    field.on_focus_in(move || editing.set(true));
    field.on_focus_out(move || editing.set(false));
    effect(move || {
        if editing.get() {
            on_key_with(
                "escape",
                KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    ..Default::default()
                },
                move |_| dock.finish_search(),
            );
        }
    });
    let query = signal(String::new());
    let count = signal(0u32);
    effect(move || {
        let target = dock.target.get();
        let value = query.get();
        if let Some(api) = target.and_then(|surface| surface.api::<GhosttyTerminalApi>()) {
            if value.is_empty() {
                api.clear_search();
                count.set(0);
            } else {
                count.set(api.search(value));
            }
        }
    });
    let next = move || {
        if let Some(api) = dock.api() {
            api.find_next();
        }
    };
    view()
        .w_full()
        .min_w(px(0.))
        .px_1p5()
        .py_1()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap_0p5()
        .bg(|| theme().card)
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            field_frame()
                .flex_1()
                .h(px(26.))
                .child(lucide_icon(Lucide::Search, 13., || {
                    color(theme().muted_foreground)
                }))
                .child(
                    inline_input()
                        .element_ref(&field)
                        .flex_1()
                        .auto_focus(true)
                        .test_id("terminal-query")
                        .placeholder(tr_string("terminal.find"))
                        .value(move || query.get())
                        .on_change(move |value: &str| query.set(value.to_owned()))
                        .on_submit(move |_: &str| next()),
                )
                .child(when(
                    move || !query.with(String::is_empty),
                    move || {
                        text(move || count.get().to_string())
                            .text_size(px(12.))
                            .text_color(move || {
                                if count.get() == 0 {
                                    theme().destructive
                                } else {
                                    theme().muted_foreground
                                }
                            })
                    },
                )),
        )
        .child(
            action(Lucide::ChevronUp, "terminal.previous", move || {
                if let Some(api) = dock.api() {
                    api.find_prev();
                }
            })
            .disabled(move || count.get() == 0),
        )
        .child(
            action(Lucide::ChevronDown, "terminal.next", next).disabled(move || count.get() == 0),
        )
        .child(
            action(Lucide::X, "terminal.dismiss", move || dock.finish_search())
                .test_id("terminal-dismiss"),
        )
}

#[cfg(test)]
mod tests;
