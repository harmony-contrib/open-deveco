//! Services tool window for browsing and opening manageable workspace services.
//! Closing this panel never stops any running service.
use crate::{
    controls::{icon_button, lucide_icon, menu_divider, popup_menu, secondary_button},
    i18n::tr,
    icons::Lucide,
    store::{self, BottomTab, RightPanelTab, dock::Tool},
};
use nsh_base::theme;
use nsh_core::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ServiceKind {
    Run,
    Debug,
    Build,
    Terminal,
    Previewer,
}

impl ServiceKind {
    pub(crate) const ALL: [Self; 5] = [
        Self::Run,
        Self::Debug,
        Self::Build,
        Self::Terminal,
        Self::Previewer,
    ];

    fn label_key(self) -> &'static str {
        match self {
            Self::Run => "tabs.run",
            Self::Debug => "tabs.debug",
            Self::Build => "tabs.build",
            Self::Terminal => "tabs.terminal",
            Self::Previewer => "tabs.previewer",
        }
    }

    fn icon(self) -> Lucide {
        match self {
            Self::Run => Lucide::Play,
            Self::Debug => Lucide::Bug,
            Self::Build => Lucide::Hammer,
            Self::Terminal => Lucide::SquareTerminal,
            Self::Previewer => Lucide::Smartphone,
        }
    }

    fn tool(self) -> Tool {
        match self {
            Self::Run => Tool::Bottom(BottomTab::Run),
            Self::Debug => Tool::Bottom(BottomTab::Debug),
            Self::Build => Tool::Bottom(BottomTab::BuildOutput),
            Self::Terminal => Tool::Bottom(BottomTab::Terminal),
            Self::Previewer => Tool::Right(RightPanelTab::Previewer),
        }
    }

    fn open(self) {
        let tool = self.tool();
        if !tool.visible() {
            tool.toggle();
        }
    }

    fn from_active_tool() -> Option<Self> {
        let active = store::active_bottom_tab();
        match active {
            BottomTab::Run => Some(Self::Run),
            BottomTab::Debug => Some(Self::Debug),
            BottomTab::BuildOutput => Some(Self::Build),
            BottomTab::Terminal => Some(Self::Terminal),
            _ if RightPanelTab::Previewer.visible() => Some(Self::Previewer),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
struct ServicesState {
    items: Vec<ServiceKind>,
    selected: Option<ServiceKind>,
    expanded: bool,
    adding: bool,
    show_status: bool,
}

impl Default for ServicesState {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            selected: None,
            expanded: true,
            adding: false,
            show_status: true,
        }
    }
}

fn state() -> Signal<ServicesState> {
    crate::projects::local::<ServicesState>()
}

fn add_service(kind: ServiceKind) {
    state().update(|s| {
        if !s.items.contains(&kind) {
            s.items.push(kind);
        }
        s.selected = Some(kind);
        s.expanded = true;
        s.adding = false;
    });
}

fn remove_service(kind: ServiceKind) {
    state().update(|s| {
        s.items.retain(|item| *item != kind);
        if s.selected == Some(kind) {
            s.selected = s.items.first().copied();
        }
    });
}

fn select_opened_service() {
    if let Some(kind) = ServiceKind::from_active_tool() {
        state().update(|s| {
            if s.items.contains(&kind) {
                s.selected = Some(kind);
                s.expanded = true;
            }
        });
    }
}

fn hide_panel() {
    let tool = Tool::Bottom(BottomTab::Services);
    if tool.visible() {
        tool.toggle();
    }
}

pub(crate) fn panel() -> impl IntoElement {
    let empty = computed(|| state().with(|s| s.items.is_empty()));
    let has_selection = computed(|| state().with(|s| s.selected.is_some()));
    let expanded = computed(|| state().with(|s| s.expanded));
    let adding = computed(|| state().with(|s| s.adding));
    let show_status = computed(|| state().with(|s| s.show_status));

    view()
        .test_id("services.panel")
        .size_full()
        .flex_col()
        .bg(|| theme().background)
        .on_key_down(move |ev: &KeyEvent| {
            if ev.key.eq_ignore_ascii_case("escape") && state().with_untracked(|s| s.adding) {
                state().update(|s| s.adding = false);
            }
        })
        // Outer toolbar: Title, Select Opened Service, Options, Hide.
        .child(
            super::panel_toolbar()
                .child(super::panel_title(BottomTab::Services))
                .child(view().flex_1())
                .child(
                    icon_button(
                        Lucide::Crosshair,
                        tr("services.select_opened"),
                        || false,
                        select_opened_service,
                    )
                    .disabled(move || empty.get())
                    .test_id("services.select_opened"),
                )
                .child(
                    popup_menu()
                        .trigger(
                            view()
                                .test_id("services.options")
                                .accessible(true)
                                .focusable(true)
                                .label(tr("services.options"))
                                .cursor_pointer()
                                .w(px(24.))
                                .h(px(24.))
                                .items_center()
                                .justify_center()
                                .rounded(px(4.))
                                .hover(|s| s.bg(|| theme().accent))
                                .child(lucide_icon(Lucide::EllipsisVertical, 14., || {
                                    color(theme().muted_foreground)
                                })),
                        )
                        .child(
                            crate::controls::icon_menu_check_action_with_shortcut(
                                move || show_status.get(),
                                tr("services.view_options"),
                                "",
                                || state().update(|s| s.show_status = !s.show_status),
                            )
                            .test_id("services.view_options"),
                        )
                        .child(menu_divider())
                        .child(
                            crate::controls::icon_menu_action(
                                Some(Lucide::ExternalLink),
                                tr("services.open_new_tab"),
                                None,
                                || {
                                    if let Some(kind) = state().with_untracked(|s| s.selected) {
                                        kind.open();
                                    }
                                },
                            )
                            .disabled(move || !has_selection.get())
                            .test_id("services.open_new_tab"),
                        ),
                )
                .child(
                    icon_button(Lucide::Minus, tr("services.hide"), || false, hide_panel)
                        .test_id("services.hide"),
                ),
        )
        // Inner toolbar: Add Service, Expand All, Collapse All.
        .child(
            view()
                .w_full()
                .h(px(28.))
                .px_2()
                .flex_row()
                .items_center()
                .gap_1()
                .border_b_1()
                .border_color(|| theme().border)
                .child(
                    secondary_button(tr("services.add"), || {
                        state().update(|s| s.adding = !s.adding);
                    })
                    .test_id("services.add"),
                )
                .child(
                    icon_button(
                        Lucide::ChevronsDown,
                        tr("services.expand_all"),
                        || false,
                        || {
                            state().update(|s| s.expanded = true);
                        },
                    )
                    .disabled(move || empty.get())
                    .test_id("services.expand_all"),
                )
                .child(
                    icon_button(
                        Lucide::ChevronsUp,
                        tr("services.collapse_all"),
                        || false,
                        || {
                            state().update(|s| s.expanded = false);
                        },
                    )
                    .disabled(move || empty.get())
                    .test_id("services.collapse_all"),
                )
                .child(view().flex_1()),
        )
        // Inline Add Service picker (cancellable via Cancel or Escape).
        .child(when(
            move || adding.get(),
            || {
                view()
                    .test_id("services.add_picker")
                    .w_full()
                    .p_2()
                    .gap_1p5()
                    .flex_col()
                    .border_b_1()
                    .border_color(|| theme().border)
                    .bg(|| theme().muted)
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(
                                text(tr("services.add_title"))
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .flex_1(),
                            )
                            .child(
                                secondary_button(tr("services.cancel"), || {
                                    state().update(|s| s.adding = false);
                                })
                                .test_id("services.cancel"),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap_1()
                            .children(ServiceKind::ALL.map(|kind| {
                                secondary_button(tr(kind.label_key()), move || add_service(kind))
                                    .test_id(match kind {
                                        ServiceKind::Run => "services.add.run",
                                        ServiceKind::Debug => "services.add.debug",
                                        ServiceKind::Build => "services.add.build",
                                        ServiceKind::Terminal => "services.add.terminal",
                                        ServiceKind::Previewer => "services.add.previewer",
                                    })
                            })),
                    )
            },
        ))
        // Tree body or empty state.
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .p_2()
                .flex_col()
                .gap_1()
                .child(when(
                    move || empty.get(),
                    || {
                        view()
                            .test_id("services.empty")
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .child(
                                text(tr("services.empty"))
                                    .text_size(px(12.5))
                                    .text_color(|| theme().muted_foreground),
                            )
                    },
                ))
                .child(when(
                    move || !empty.get(),
                    move || {
                        let group_label = move || {
                            let count = state().with(|s| s.items.len());
                            SharedString::from(format!("{} ({count})", tr("services.title")()))
                        };
                        view()
                            .flex_col()
                            .gap_1()
                            .child(
                                nsh_base::button()
                                    .test_id("services.group")
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .px_1p5()
                                    .py_1()
                                    .rounded(px(4.))
                                    .on_press(|| state().update(|s| s.expanded = !s.expanded))
                                    .child(lucide_icon(
                                        if expanded.get() {
                                            Lucide::ChevronDown
                                        } else {
                                            Lucide::ChevronRight
                                        },
                                        13.,
                                        || color(theme().muted_foreground),
                                    ))
                                    .child(text(group_label).text_size(px(12.5))),
                            )
                            .child(when(
                                move || expanded.get(),
                                move || {
                                    view()
                                        .test_id("services.tree")
                                        .flex_col()
                                        .pl_4()
                                        .gap_0p5()
                                        .child(each(
                                            || state().with(|s| s.items.clone()),
                                            |kind| format!("{kind:?}"),
                                            move |item, _| {
                                                let kind = item.get_untracked();
                                                let selected = move || {
                                                    state().with(|s| s.selected == Some(kind))
                                                };
                                                let row_id = match kind {
                                                    ServiceKind::Run => "services.item.run",
                                                    ServiceKind::Debug => "services.item.debug",
                                                    ServiceKind::Build => "services.item.build",
                                                    ServiceKind::Terminal => {
                                                        "services.item.terminal"
                                                    }
                                                    ServiceKind::Previewer => {
                                                        "services.item.previewer"
                                                    }
                                                };
                                                let open_id = match kind {
                                                    ServiceKind::Run => "services.open.run",
                                                    ServiceKind::Debug => "services.open.debug",
                                                    ServiceKind::Build => "services.open.build",
                                                    ServiceKind::Terminal => {
                                                        "services.open.terminal"
                                                    }
                                                    ServiceKind::Previewer => {
                                                        "services.open.previewer"
                                                    }
                                                };
                                                let remove_id = match kind {
                                                    ServiceKind::Run => "services.remove.run",
                                                    ServiceKind::Debug => "services.remove.debug",
                                                    ServiceKind::Build => "services.remove.build",
                                                    ServiceKind::Terminal => {
                                                        "services.remove.terminal"
                                                    }
                                                    ServiceKind::Previewer => {
                                                        "services.remove.previewer"
                                                    }
                                                };
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1()
                                                    .px_1p5()
                                                    .py_1()
                                                    .rounded(px(4.))
                                                    .bg(move || {
                                                        if selected() {
                                                            theme().accent
                                                        } else {
                                                            nsh_core::Color::TRANSPARENT.into()
                                                        }
                                                    })
                                                    .child(
                                                        nsh_base::button()
                                                            .test_id(row_id)
                                                            .flex_1()
                                                            .flex_row()
                                                            .items_center()
                                                            .gap_1p5()
                                                            .on_press(move || {
                                                                state().update(|s| {
                                                                    s.selected = Some(kind)
                                                                });
                                                            })
                                                            .child(lucide_icon(
                                                                kind.icon(),
                                                                13.,
                                                                || color(theme().muted_foreground),
                                                            ))
                                                            .child(
                                                                text(tr(kind.label_key()))
                                                                    .text_size(px(12.5))
                                                                    .flex_1()
                                                                    .truncate(),
                                                            )
                                                            .child(when(
                                                                move || show_status.get(),
                                                                move || {
                                                                    let active =
                                                                        kind.tool().visible();
                                                                    text(if active {
                                                                        tr("services.status_open")()
                                                                    } else {
                                                                        tr("services.status_idle")()
                                                                    })
                                                                    .text_size(px(11.))
                                                                    .text_color(|| {
                                                                        theme().muted_foreground
                                                                    })
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        icon_button(
                                                            Lucide::ExternalLink,
                                                            tr("services.open_new_tab"),
                                                            || false,
                                                            move || kind.open(),
                                                        )
                                                        .test_id(open_id),
                                                    )
                                                    .child(
                                                        icon_button(
                                                            Lucide::X,
                                                            tr("services.remove"),
                                                            || false,
                                                            move || remove_service(kind),
                                                        )
                                                        .test_id(remove_id),
                                                    )
                                            },
                                        ))
                                },
                            ))
                    },
                )),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LanguageOption;

    #[test]
    fn services_panel_empty_state_add_cancel_and_hide_preserves_services() -> Result<(), String> {
        #[component]
        fn ServicesHarness() -> impl IntoElement {
            untracked(|| {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                crate::plugins::initialize();
                store::select_bottom_stripe_tab(BottomTab::Services);
            });
            view()
                .size_full()
                .flex_col()
                .child(text(|| {
                    state().with(|s| {
                        format!(
                            "count={} expanded={} selected={:?} adding={} services_vis={}",
                            s.items.len(),
                            s.expanded,
                            s.selected,
                            s.adding,
                            BottomTab::Services.visible()
                        )
                    })
                }))
                .child(panel())
        }

        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<ServicesHarness>(),
        ))
        .unwrap();
        app.wait_for("id:services.empty")?;
        app.wait_for("text:count=0 expanded=true selected=None adding=false services_vis=true")?;

        // Add picker can be opened and cancelled cleanly without adding any service.
        app.press("id:services.add")?;
        app.wait_for("id:services.add_picker")?;
        app.press("id:services.cancel")?;
        app.wait_for("text:count=0 expanded=true selected=None adding=false services_vis=true")?;

        // Add Run service -> tree populated, expand/collapse works.
        app.press("id:services.add")?;
        app.wait_for("id:services.add.run")?;
        app.press("id:services.add.run")?;
        app.wait_for("id:services.item.run")?;
        app.wait_for(
            "text:count=1 expanded=true selected=Some(Run) adding=false services_vis=true",
        )?;

        app.press("id:services.collapse_all")?;
        app.wait_for(
            "text:count=1 expanded=false selected=Some(Run) adding=false services_vis=true",
        )?;
        app.press("id:services.expand_all")?;
        app.wait_for(
            "text:count=1 expanded=true selected=Some(Run) adding=false services_vis=true",
        )?;

        // Hiding the Services panel does not clear managed services.
        app.press("id:services.hide")?;
        app.wait_for(
            "text:count=1 expanded=true selected=Some(Run) adding=false services_vis=false",
        )?;
        Ok(())
    }
}
