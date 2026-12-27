//! The two tool window bars and the searchable More Tool Windows popover.
use super::*;
use crate::controls::{command_shortcut_label, popup_selection};
use crate::store::dock::{self, Mode, Slot, Tool};

const LOCATIONS: [(Slot, &str); 6] = [
    (Slot::LeftTop, "dock.left_top"),
    (Slot::LeftBottom, "dock.left_bottom"),
    (Slot::BottomLeft, "dock.bottom_left"),
    (Slot::BottomRight, "dock.bottom_right"),
    (Slot::RightBottom, "dock.right_bottom"),
    (Slot::RightTop, "dock.right_top"),
];
const MODES: [(Mode, &str); 5] = [
    (Mode::Dock, "dock.pinned"),
    (Mode::DockUnpinned, "dock.unpinned"),
    (Mode::Undock, "dock.undock"),
    (Mode::Float, "dock.float"),
    (Mode::Window, "dock.window"),
];

// Device Manager and Partner SDK have their own windows. They participate in
// search and pinning, but never occupy a dock slot. OHPM Index is a dock tool
// whose detached modes share the same geometry and actions.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    Panel(Tool),
    Device,
    PartnerSdk,
    Coverage,
    Survey,
    Feedback,
}

impl Entry {
    const WINDOWS: [Self; 2] = [Self::Device, Self::PartnerSdk];

    fn key(self) -> &'static str {
        match self {
            Self::Panel(tool) => tool.key(),
            Self::Device => "tabs.device",
            Self::PartnerSdk => "kit.partner",
            Self::Coverage => "testing.coverage",
            Self::Survey => "maintenance.survey",
            Self::Feedback => "maintenance.feedback",
        }
    }

    fn pinnable(self) -> bool {
        !matches!(self, Self::Feedback | Self::Survey)
    }

    fn title(self) -> &'static str {
        if self == Self::Panel(Tool::Bottom(BottomTab::Git)) && store::git::selected().is_none() {
            "vcs.open"
        } else {
            self.key()
        }
    }

    fn plugin_id(self) -> Option<&'static str> {
        match self {
            Self::Panel(tool) => tool.plugin_id(),
            _ => None,
        }
    }

    fn display_title(self) -> SharedString {
        match self {
            Self::Panel(tool) if tool.plugin_id().is_some() => tool.display_title(),
            _ => tr(self.title())(),
        }
    }

    fn icon(self) -> Lucide {
        match self {
            Self::Panel(tool) => tool.icon(),
            Self::Device => crate::icons::DEVICE_MANAGER_ICON,
            Self::PartnerSdk => Lucide::Package,
            Self::Coverage => Lucide::ShieldCheck,
            Self::Survey => Lucide::MessageCircleQuestionMark,
            Self::Feedback => Lucide::MessageSquare,
        }
    }

    fn visible(self) -> bool {
        match self {
            Self::Panel(tool) => tool.visible(),
            Self::Device => store::show_device_window(),
            Self::PartnerSdk => store::kit::partners(),
            Self::Coverage => store::coverage_view_visible(),
            Self::Survey => false,
            Self::Feedback => crate::maintenance::feedback_open(),
        }
    }

    fn toggle(self) {
        match self {
            Self::Panel(tool) => tool.toggle(),
            Self::Device => store::toggle_device_window(),
            Self::PartnerSdk => store::kit::toggle_partners(),
            Self::Coverage => store::open_coverage_report(),
            Self::Survey => crate::maintenance::open_survey(),
            Self::Feedback => crate::maintenance::open_feedback(),
        }
        if self == Self::Panel(Tool::Right(RightPanelTab::QuickStart)) && self.visible() {
            crate::workspace::quick_start::focus_panel();
        }
    }

    fn in_stripe(self) -> bool {
        match self {
            Self::Panel(tool) => tool.in_stripe(),
            Self::Survey => true,
            Self::Feedback => true,
            _ => self.visible() || store::stripe_tool_pinned(self.key()),
        }
    }

    fn remove(self) {
        match self {
            Self::Panel(tool) => tool.remove(),
            Self::Survey => {}
            Self::Feedback => {}
            _ => {
                if self.visible() {
                    self.toggle();
                }
                if store::stripe_tool_pinned(self.key()) {
                    store::toggle_stripe_pin(self.key());
                }
            }
        }
    }

    fn pin_label(self) -> SharedString {
        if store::stripe_tool_pinned(self.key()) {
            tr("stripe.unpin")()
        } else {
            tr("stripe.pin")()
        }
    }

    fn group(self) -> usize {
        match self {
            Self::Panel(tool) => match tool.slot() {
                Slot::LeftTop | Slot::LeftBottom => 0,
                Slot::BottomLeft | Slot::BottomRight => 1,
                Slot::RightTop | Slot::RightBottom => 2,
            },
            _ => 2,
        }
    }

    fn matches(self, needle: &str) -> bool {
        if needle.is_empty() {
            return true;
        }
        if let Some(pid) = self.plugin_id() {
            let mut names =
                format!("{} {}", self.key(), crate::plugins::dock_tools::title(pid)).to_lowercase();
            let compact = names.replace([' ', '-', '_'], "");
            names.push(' ');
            return needle
                .split_whitespace()
                .all(|word| names.contains(word) || compact.contains(word));
        }
        // Keep common menu names searchable even when the stripe uses a
        // shorter caption, and accept English names in localized workspaces.
        let aliases: &[&str] = match self {
            Self::Panel(Tool::Bottom(BottomTab::Reports)) => &["cloud.reports", "coverage.title"],
            Self::Panel(Tool::Bottom(BottomTab::Git)) => &["vcs.open", "vcs.git"],
            Self::Panel(Tool::Bottom(BottomTab::ApiChange)) => &["migration.sdk"],
            Self::Panel(Tool::Bottom(BottomTab::MigrateAssistant)) => {
                &["migration.model_title", "transfer.migrate", "build.migrate"]
            }
            Self::Panel(Tool::Right(RightPanelTab::QuickStart)) => &["learn.arkts"],
            Self::Panel(Tool::Right(RightPanelTab::Hierarchy)) => &["source.calls", "source.types"],
            Self::Panel(Tool::Left(LeftToolTab::OhpmIndex)) => {
                &["kit.ohpm", "menu.open_ohpm", "tabs.ohpm"]
            }
            Self::Panel(Tool::Ohpm) => &["kit.ohpm", "menu.open_ohpm", "tabs.ohpm_index"],
            Self::Device => &["panels.device_title"],
            Self::Coverage => &["coverage.title", "cloud.reports"],
            _ => &[],
        };
        let mut names = self.key().to_owned();
        for key in std::iter::once(self.title()).chain(aliases.iter().copied()) {
            names.push(' ');
            names.push_str(&nsh_core::t!(key));
            names.push(' ');
            names.push_str(&nsh_core::t!(key, locale = "en"));
        }
        let names = names.to_lowercase();
        let compact = names.replace([' ', '-', '_'], "");
        needle
            .split_whitespace()
            .all(|word| names.contains(word) || compact.contains(word))
    }
}

pub(super) fn tool_options(tool: Tool, label: &'static str) -> impl IntoElement {
    crate::controls::icon_menu(Lucide::EllipsisVertical, label, 26.)
        .children(context_actions(Entry::Panel(tool)))
}

fn context_actions(entry: Entry) -> Vec<AnyElement> {
    if entry == Entry::Feedback {
        return Vec::new();
    }
    let mut actions = vec![
        context_menu_action(
            Some(Lucide::PanelLeft),
            tr("context.toggle_tool"),
            None,
            || false,
            move || entry.toggle(),
        )
        .into_element(),
    ];
    if let Entry::Panel(tool) = entry {
        actions.push(
            when(
                move || !tool.mode().is_docked(),
                move || {
                    context_menu_action(
                        Some(Lucide::PanelLeft),
                        tr("dock.dock"),
                        None,
                        || false,
                        move || tool.set_mode(Mode::Dock),
                    )
                },
            )
            .into_element(),
        );
        actions.push(
            context_submenu(
                None,
                tr("stripe.view_mode"),
                MODES.map(|(mode, label)| {
                    context_menu_action(
                        None,
                        tr(label),
                        None,
                        move || tool.mode() == mode,
                        move || tool.set_mode(mode),
                    )
                    .into_element()
                }),
            )
            .into_element(),
        );
        actions.push(
            context_submenu(
                None,
                tr("stripe.move_to"),
                LOCATIONS.map(|(slot, label)| {
                    context_menu_action(
                        None,
                        tr(label),
                        None,
                        move || tool.slot() == slot,
                        move || tool.move_to(slot),
                    )
                    .into_element()
                }),
            )
            .into_element(),
        );
    }
    actions.extend([
        menu_divider().into_element(),
        context_menu_action(
            Some(Lucide::Pin),
            move || entry.pin_label(),
            None,
            || false,
            move || store::toggle_stripe_pin(entry.key()),
        )
        .into_element(),
        context_menu_action(
            Some(Lucide::CircleMinus),
            tr("stripe.remove"),
            None,
            || false,
            move || entry.remove(),
        )
        .into_element(),
    ]);
    if let Entry::Panel(tool) = entry {
        actions.push(crate::panels::maximize_context_menu_item(tool));
    }
    actions.extend([
        menu_divider().into_element(),
        context_menu_action(
            Some(Lucide::RotateCcw),
            tr("stripe.reset"),
            None,
            || false,
            store::reset_stripe_pins,
        )
        .into_element(),
    ]);
    actions
}

fn search(query: &str) -> Vec<Entry> {
    let needle = query.trim().to_lowercase();
    let mut entries = dock::tools()
        .filter(|tool| {
            *tool != Tool::Left(LeftToolTab::Git) || crate::plugins::vcs::commit_available()
        })
        .map(Entry::Panel)
        .chain(Entry::WINDOWS)
        .chain([Entry::Coverage, Entry::Survey, Entry::Feedback])
        .filter(|entry| !entry.in_stripe() && entry.matches(&needle))
        .collect::<Vec<_>>();
    entries.sort_by_cached_key(|entry| entry.group());
    entries
}

// Popup rows are transient. Keep commands in their project window's owner
// even when closing the popover or changing a stripe disposes the row.
#[derive(Clone, Copy)]
struct Chooser {
    owner: Owner,
    shown: Signal<bool>,
}

impl Chooser {
    fn open(self, entry: Entry) {
        self.owner.run(|| {
            if !entry.visible() {
                entry.toggle();
            }
            self.shown.set(false);
        });
    }
}

fn result_row(entry: Entry, index: usize, selected: Signal<usize>, popup: Chooser) -> View {
    let key = entry.key();
    let shortcut = computed(move || command_shortcut_label(key));
    let row = element_ref();
    effect(move || {
        if selected.get() == index {
            row.reveal(Default::default());
        }
    });
    let row_view = view()
        .element_ref(&row)
        .test_id(&format!("stripe.row.{key}"))
        .w_full()
        .h(move || px(crate::theme::display::stripe_more_row_height()))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .px_1()
        .gap_1()
        .rounded(px(4.))
        .style_when(move || selected.get() == index, |s| s.bg(|| theme().accent))
        .hover(|s| s.bg(|| theme().accent))
        .child(
            crate::controls::button()
                .test_id(&format!("stripe.open.{key}"))
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .px_1p5()
                .flex_row()
                .items_center()
                .justify_start()
                .gap_1p5()
                .cursor_pointer()
                .on_press(move || popup.open(entry))
                .child(if let Some(pid) = entry.plugin_id() {
                    crate::plugins::dock_tools::icon_element(pid, 13.5, move || {
                        color(if entry.visible() {
                            theme().ring
                        } else {
                            theme().muted_foreground
                        })
                    })
                } else {
                    lucide_icon(entry.icon(), 13.5, move || {
                        color(if entry.visible() {
                            theme().ring
                        } else {
                            theme().muted_foreground
                        })
                    })
                    .into_element()
                })
                .child(
                    text(move || entry.display_title())
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().popover_foreground),
                )
                .child(when(
                    move || !shortcut.get().is_empty(),
                    move || {
                        view()
                            .test_id(&format!("stripe.shortcut.{key}"))
                            .flex_shrink_0()
                            .pl_1()
                            .child(
                                text(move || shortcut.get())
                                    .text_size(px(10.5))
                                    .text_color(|| theme().muted_foreground),
                            )
                    },
                )),
        );
    if entry.pinnable() {
        row_view.child(
            nsh_base::button()
                .test_id(&format!("stripe.pin.{key}"))
                .accessibility_label(move || entry.pin_label())
                .w(px(20.))
                .h(px(20.))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(|| theme().sidebar_primary))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(move || entry.pin_label()))
                .on_press(move || popup.owner.run(|| store::toggle_stripe_pin(key)))
                .child(lucide_icon(Lucide::Pin, 12.5, move || {
                    color(if store::stripe_tool_pinned(key) {
                        theme().ring
                    } else {
                        theme().muted_foreground.opacity(0.45)
                    })
                })),
        )
    } else {
        row_view
    }
}

fn chooser(popup: Chooser, max_h: impl Fn() -> f32 + Copy + 'static) -> View {
    let query = signal(String::new());
    let results = computed(move || search(&query.get()));
    let selected = popup_selection(move || results.with(Vec::len));
    let filtering = move || !query.get().is_empty();
    effect(move || {
        let len = results.with(Vec::len);
        let current = selected.get_untracked();
        if len == 0 {
            if current != 0 {
                selected.set(0);
            }
        } else if current >= len {
            selected.set(len - 1);
        }
    });
    let search_bar = view()
        .style_when(
            move || !filtering(),
            |s| {
                s.absolute()
                    .top(px(0.))
                    .left(px(0.))
                    .w(px(1.))
                    .h(px(1.))
                    .opacity(0.)
                    .pointer_events(PointerEvents::None)
            },
        )
        .style_when(filtering, |s| {
            s.relative()
                .w_full()
                .h(px(26.))
                .px_2()
                .mb_1()
                .flex_row()
                .items_center()
                .gap_1p5()
                .rounded(move || theme().radius)
                .bg(move || theme().background)
                .border_1()
                .border_color(move || theme().ring)
                .opacity(1.)
        })
        .child(when(filtering, || {
            lucide_icon(Lucide::Search, 12.5, || color(theme().muted_foreground))
        }))
        .child(
            crate::controls::inline_input_with_ref(element_ref())
                .test_id("stripe.search")
                .auto_focus(true)
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .text_size(px(12.5))
                .placeholder(crate::i18n::tr_string("stripe.search"))
                .value(move || query.get())
                .on_change(move |value: &str| {
                    selected.set(0);
                    query.set(value.to_owned());
                })
                .on_submit(move |_: &str| {
                    if let Some(entry) = results.with(|rows| rows.get(selected.get()).copied()) {
                        popup.open(entry);
                    }
                }),
        );
    view()
        .test_id("stripe.chooser")
        .w(px(300.))
        .p_1()
        .flex_col()
        .gap_0p5()
        .relative()
        .child(search_bar)
        .child(scroll().max_h(move || px(max_h())).w_full().child(
            view().w_full().flex_col().child(dynamic(move || {
                let mut children: Vec<AnyElement> = results
                    .get()
                    .into_iter()
                    .enumerate()
                    .map(|(index, entry)| result_row(entry, index, selected, popup).into_element())
                    .collect();
                if children.is_empty() {
                    let message = if query.get().trim().is_empty() {
                        tr("stripe.all_resident")
                    } else {
                        tr("stripe.empty")
                    };
                    children.push(
                        text(message)
                            .px_2()
                            .py_1p5()
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground)
                            .into_element(),
                    );
                }
                children
            })),
        ))
        .child(menu_divider())
        .child(
            nsh_base::button()
                .test_id("stripe.reset")
                .on_press(move || popup.owner.run(store::reset_stripe_pins))
                .w_full()
                .h(px(22.))
                .px_2()
                .flex_row()
                .items_center()
                .justify_start()
                .gap_1p5()
                .rounded(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .child(lucide_icon(Lucide::RotateCcw, 12., || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(tr("stripe.reset"))
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                ),
        )
}

fn more_tools(max_chooser_height: impl Fn() -> f32 + Copy + 'static) -> impl IntoElement {
    let shown = signal(false);
    let trigger_ref = element_ref();
    trigger_ref.on_focus_in(move || {
        trigger_ref.reveal(Default::default());
        #[cfg(test)]
        tests::mark_more_focused();
    });
    let controls = Chooser {
        owner: Owner::current(),
        shown,
    };
    popup(Placement::Right)
        .align(Align::Start)
        .open(move || Some(shown.get()))
        .on_open_change(move |event: &nsh_base::PopoverEvent| {
            if let nsh_base::PopoverEvent::OpenChange(open, reason) = event {
                shown.set(*open);
                if !*open && *reason == nsh_base::OpenChangeReason::Cancel {
                    crate::projects::after_render(move || trigger_ref.focus());
                }
            }
        })
        .trigger(
            view()
                .element_ref(&trigger_ref)
                .test_id("stripe.more")
                .accessible(true)
                .focusable(true)
                .label(tr("stripe.more_tools"))
                .cursor_pointer()
                .w(move || px(crate::theme::display::stripe_button_width()))
                .h(move || px(crate::theme::display::stripe_row_height()))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(tr("stripe.more_tools")))
                .child(
                    view()
                        .w(move || px(crate::theme::display::stripe_inner_size()))
                        .h(move || px(crate::theme::display::stripe_inner_size()))
                        .rounded(move || px(crate::theme::display::stripe_inner_radius()))
                        .items_center()
                        .justify_center()
                        .style_when(move || shown.get(), |s| s.bg(|| theme().sidebar_primary))
                        .hover(|s| s.bg(|| theme().accent))
                        .active(|s| s.opacity(0.84))
                        .child(crate::controls::reactive_lucide_icon(
                            Lucide::Ellipsis,
                            move || crate::theme::display::stripe_icon_size() - 1.,
                            move || {
                                color(if shown.get() {
                                    theme().sidebar_primary_foreground
                                } else {
                                    theme().muted_foreground
                                })
                            },
                        )),
                ),
        )
        .child(when(
            move || shown.get(),
            move || chooser(controls, max_chooser_height),
        ))
}

fn icon(entry: Entry, dock_focus: Option<Signal<bool>>) -> View {
    let row_ref = element_ref();
    row_ref.on_focus_in(move || row_ref.reveal(Default::default()));
    let was_visible = signal(false);
    effect(move || {
        let visible = entry.visible();
        if visible && !was_visible.get_untracked() {
            crate::projects::after_render(move || row_ref.reveal(Default::default()));
        }
        was_visible.set(visible);
    });
    let button = if let Some(pid) = entry.plugin_id() {
        let highlighted = move || {
            entry.visible()
                && match entry {
                    Entry::Panel(tool) if tool.mode().is_docked() => {
                        dock_focus.is_some_and(|s| s.get())
                    }
                    _ => crate::windows::tool_focused(entry.key()),
                }
        };
        let active = move || entry.visible();
        nsh_base::button()
            .accessibility_label(move || entry.display_title())
            .tooltip(hint_tooltip(move || entry.display_title()))
            .selected(active)
            .on_press(move || entry.toggle())
            .cursor_pointer()
            .w(move || px(crate::theme::display::stripe_button_width()))
            .h(move || px(crate::theme::display::stripe_button_height()))
            .min_h(move || px(crate::theme::display::stripe_button_min_height()))
            .items_center()
            .justify_center()
            .child(
                view()
                    .w(move || px(crate::theme::display::stripe_inner_size()))
                    .h(move || px(crate::theme::display::stripe_inner_size()))
                    .rounded(move || px(crate::theme::display::stripe_inner_radius()))
                    .items_center()
                    .justify_center()
                    .bg(move || {
                        if highlighted() {
                            theme().primary
                        } else if active() {
                            theme().sidebar_primary
                        } else {
                            AdaptiveColor::TRANSPARENT
                        }
                    })
                    .hover(|s| {
                        s.bg(move || {
                            if highlighted() {
                                theme().primary.opacity(0.92)
                            } else if active() {
                                theme().sidebar_primary
                            } else {
                                theme().accent
                            }
                        })
                    })
                    .child(crate::plugins::dock_tools::icon_element(
                        pid,
                        19.,
                        move || {
                            color(if highlighted() {
                                theme().primary_foreground
                            } else if active() {
                                theme().sidebar_primary_foreground
                            } else {
                                theme().muted_foreground
                            })
                        },
                    )),
            )
            .into_element()
    } else {
        stripe_button(
            move || match entry {
                Entry::Panel(tool) if tool.mode().is_docked() => {
                    dock_focus.is_some_and(|s| s.get())
                }
                _ => crate::windows::tool_focused(entry.key()),
            },
            entry.icon(),
            move || entry.title(),
            move || entry.visible(),
            move || entry.toggle(),
        )
        .into_element()
    };
    let drop_before = signal(None::<bool>);
    let trigger = if entry.pinnable() {
        with_context_menu(button, context_actions(entry)).into_element()
    } else {
        button
    };
    let row = view()
        .element_ref(&row_ref)
        .test_id(&format!("stripe.tool.{}", entry.key()))
        .w_full()
        .h(move || px(crate::theme::display::stripe_row_height()))
        .flex_shrink_0()
        .relative()
        .items_center()
        .justify_center()
        .child(trigger);
    let row = if let Entry::Panel(tool) = entry {
        row.drag_value(DragValue::new(dock::DockDrag(tool)))
            .drag_preview(
                view()
                    .px_2()
                    .py_1()
                    .rounded(px(6.))
                    .bg(|| theme().popover)
                    .border_1()
                    .border_color(|| theme().border)
                    .child(
                        text(move || entry.display_title())
                            .text_size(px(12.))
                            .text_color(|| theme().popover_foreground),
                    ),
            )
            .can_drop(|value: &DragValue| dock::dragged_tool(value).is_some())
            .on_drag_over(move |event: &DragEvent| {
                let dragging = dock::dragged_tool(&event.value);
                drop_before.set(
                    (dragging != Some(tool)).then(|| event.position.y < event.size.height * 0.5),
                );
            })
            .on_drag_leave(move |_: &DragEvent| drop_before.set(None))
            .on_drop(move |event: &DragEvent| {
                drop_before.set(None);
                if let Some(dragged) = dock::dragged_tool(&event.value) {
                    let before = event.position.y < event.size.height * 0.5;
                    dock::drop_on_icon(dragged, tool, before);
                }
            })
    } else {
        row
    };
    row.child(when(
        move || drop_before.get().is_some(),
        move || {
            view()
                .test_id("stripe.drop-line")
                .pointer_events(PointerEvents::None)
                .absolute()
                .left(px(4.))
                .right(px(4.))
                .h(px(2.))
                .rounded(px(1.))
                .bg(|| theme().ring)
                .style_when(move || drop_before.get() == Some(true), |s| s.top_0())
                .style_when(move || drop_before.get() == Some(false), |s| s.bottom_0())
        },
    ))
    .child(when(
        move || {
            entry == Entry::Panel(Tool::Right(RightPanelTab::Notifications))
                && crate::store::notices::unread_count() > 0
        },
        move || {
            view()
                .test_id("stripe.notifications.unread")
                .pointer_events(PointerEvents::None)
                .absolute()
                .top(move || px(crate::theme::display::stripe_badge_dot_inset().0))
                .right(move || px(crate::theme::display::stripe_badge_dot_inset().1))
                .w(px(7.))
                .h(px(7.))
                .rounded_full()
                .bg(|| theme().ring)
        },
    ))
    .child(dynamic(move || {
        let Some((label, tone)) = entry
            .plugin_id()
            .and_then(crate::plugins::dock_tools::badge)
        else {
            return Vec::new();
        };
        let badge_bg = crate::plugins::dock_tools::badge_tone_color(tone);
        let badge_el = if label.is_empty() {
            view()
                .test_id(&format!("stripe.badge.{}", entry.key()))
                .pointer_events(PointerEvents::None)
                .absolute()
                .top(move || px(crate::theme::display::stripe_badge_dot_inset().0))
                .right(move || px(crate::theme::display::stripe_badge_dot_inset().1))
                .w(px(7.))
                .h(px(7.))
                .rounded_full()
                .bg(badge_bg)
                .into_element()
        } else {
            view()
                .test_id(&format!("stripe.badge.{}", entry.key()))
                .pointer_events(PointerEvents::None)
                .absolute()
                .top(move || px(crate::theme::display::stripe_badge_pill_inset()))
                .right(move || px(crate::theme::display::stripe_badge_pill_inset()))
                .px_1()
                .min_w(px(14.))
                .h(px(13.))
                .rounded_full()
                .items_center()
                .justify_center()
                .bg(badge_bg)
                .child(
                    text(SharedString::from(label))
                        .text_size(px(9.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(|| theme().primary_foreground),
                )
                .into_element()
        };
        vec![badge_el]
    }))
}

fn segment(slot: Slot, focus: [Signal<bool>; 6]) -> AnyElement {
    let over = signal(false);
    view()
        .test_id(&format!("stripe.segment.{slot:?}"))
        .w_full()
        .min_h(px(0.))
        .flex_col()
        .items_center()
        .relative()
        .style_when(move || over.get(), |s| s.bg(|| theme().accent))
        .can_drop(|value: &DragValue| dock::dragged_tool(value).is_some())
        .on_drag_enter(move |_: &DragEvent| over.set(true))
        .on_drag_over(move |_: &DragEvent| over.set(true))
        .on_drag_leave(move |_: &DragEvent| over.set(false))
        .on_drop(move |event: &DragEvent| {
            over.set(false);
            if let Some(dragged) = dock::dragged_tool(&event.value) {
                dock::drop_on_slot(dragged, slot);
            }
        })
        .child(when(
            move || over.get(),
            move || {
                view()
                    .test_id(&format!("stripe.drop-preview.{slot:?}"))
                    .pointer_events(PointerEvents::None)
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(2.))
                    .bg(|| theme().ring)
            },
        ))
        .child(each(
            move || dock::slot_tools(slot),
            |tool| tool.key(),
            move |item, _| {
                icon(
                    Entry::Panel(item.get_untracked()),
                    Some(focus[slot as usize]),
                )
            },
        ))
        .into_element()
}

fn stripe_slot(left: bool, event: &DragEvent) -> Slot {
    let ratio = if event.size.height.0 > 0. {
        event.position.y.0 / event.size.height.0
    } else {
        0.5
    };
    if left {
        if ratio < 0.5 {
            Slot::LeftTop
        } else if ratio < 0.65 {
            Slot::LeftBottom
        } else {
            Slot::BottomLeft
        }
    } else if ratio < 0.5 {
        Slot::RightTop
    } else if ratio < 0.65 {
        Slot::RightBottom
    } else {
        Slot::BottomRight
    }
}

fn divider() -> View {
    view()
        .w(px(24.))
        .h(px(1.))
        .my_1()
        .flex_shrink_0()
        .bg(|| theme().border)
}

/// Allocate vertical budgets for top and bottom scrollable stripe groups
/// within `available` height so neither overflowing section starves the other.
fn allocate_stripe_budgets(available: f32, top_content: f32, bottom_content: f32) -> (f32, f32) {
    let available = available.max(0.0);
    let top_content = top_content.max(0.0);
    let bottom_content = bottom_content.max(0.0);
    if top_content + bottom_content <= available {
        return (top_content, bottom_content);
    }
    let half = available * 0.5;
    if top_content <= half {
        (top_content, (available - top_content).max(0.0))
    } else if bottom_content <= half {
        ((available - bottom_content).max(0.0), bottom_content)
    } else {
        (half, half)
    }
}

fn record_height(sig: Signal<Option<f32>>, height: Points) {
    let measured = height.0;
    if sig
        .get_untracked()
        .is_none_or(|prev| (prev - measured).abs() > 0.5)
    {
        sig.set(Some(measured));
    }
}

fn scrollable_stripe_group(
    id: &'static str,
    content_height: Signal<Option<f32>>,
    max_height: impl Fn() -> f32 + Copy + 'static,
    overflowing: impl Fn() -> bool + Copy + 'static,
    top_border: bool,
    content: View,
) -> impl IntoElement {
    let body = content
        .w_full()
        .flex_col()
        .items_center()
        .on_layout(move |b: &Bounds<Points>| record_height(content_height, b.size.height));
    let section = scroll()
        .test_id(id)
        .w_full()
        .min_h(px(0.))
        .flex_shrink(1.0)
        .max_h(move || px(max_height()))
        .child(body);
    if top_border {
        section.style_when(overflowing, |s| {
            s.border_t_1().border_color(|| theme().border)
        })
    } else {
        section.style_when(overflowing, |s| {
            s.border_b_1().border_color(|| theme().border)
        })
    }
}

pub(super) fn stripe(left: bool, focus: [Signal<bool>; 6]) -> impl IntoElement {
    let drop_slot = signal(None::<Slot>);
    let rail_height = signal(None::<f32>);
    let top_content = signal(None::<f32>);
    let bottom_content = signal(None::<f32>);
    let fixed_height = if left { 40.0 } else { 0.0 };
    let budgets = computed(move || {
        let total = rail_height.get()?;
        let top = top_content.get().unwrap_or(0.0);
        let bottom = bottom_content.get().unwrap_or(0.0);
        Some(allocate_stripe_budgets(
            (total - fixed_height).max(0.0),
            top,
            bottom,
        ))
    });
    let top_max = move || budgets.get().map_or(1_000_000.0, |(top, _)| top);
    let bottom_max = move || budgets.get().map_or(1_000_000.0, |(_, bottom)| bottom);
    let top_overflows = move || {
        budgets
            .get()
            .zip(top_content.get())
            .is_some_and(|((budget, _), content)| content > budget + 0.5)
    };
    let bottom_overflows = move || {
        budgets
            .get()
            .zip(bottom_content.get())
            .is_some_and(|((_, budget), content)| content > budget + 0.5)
    };
    let max_chooser_height =
        move || (rail_height.get().unwrap_or(740.0) - 96.0).clamp(140.0, 398.0);
    let rail = view()
        .w(move || px(crate::theme::display::stripe_rail_width()))
        .h_full()
        .min_h(px(0.))
        .overflow_hidden()
        .relative()
        .flex_col()
        .items_center()
        .bg(|| theme().sidebar)
        .border_color(|| theme().sidebar_border)
        .on_layout(move |b: &Bounds<Points>| record_height(rail_height, b.size.height))
        .can_drop(|value: &DragValue| dock::dragged_tool(value).is_some())
        .on_drag_over(move |event: &DragEvent| drop_slot.set(Some(stripe_slot(left, event))))
        .on_drag_leave(move |_: &DragEvent| drop_slot.set(None))
        .on_drop(move |event: &DragEvent| {
            drop_slot.set(None);
            if let Some(dragged) = dock::dragged_tool(&event.value) {
                dock::drop_on_slot(dragged, stripe_slot(left, event));
            }
        })
        .child(when(
            move || drop_slot.get().is_some(),
            move || {
                view()
                    .test_id("stripe.rail-preview")
                    .pointer_events(PointerEvents::None)
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(2.))
                    .bg(|| theme().ring)
            },
        ));
    let gap = view().flex_1().min_h(px(0.));
    if left {
        rail.test_id("stripe.left")
            .border_r_1()
            .child(scrollable_stripe_group(
                "stripe.left.top",
                top_content,
                top_max,
                top_overflows,
                false,
                view().child(segment(Slot::LeftTop, focus)),
            ))
            .child(more_tools(max_chooser_height))
            .child(gap)
            .child(scrollable_stripe_group(
                "stripe.left.bottom",
                bottom_content,
                bottom_max,
                bottom_overflows,
                true,
                view()
                    .child(segment(Slot::LeftBottom, focus))
                    .child(segment(Slot::BottomLeft, focus)),
            ))
    } else {
        rail.test_id("stripe.right")
            .border_l_1()
            .child(scrollable_stripe_group(
                "stripe.right.top",
                top_content,
                top_max,
                top_overflows,
                false,
                view()
                    .child(segment(Slot::RightTop, focus))
                    .child(divider())
                    .children(Entry::WINDOWS.map(move |entry| {
                        when(move || entry.in_stripe(), move || icon(entry, None))
                    }))
                    .child(icon(Entry::Feedback, None)),
            ))
            .child(gap)
            .child(scrollable_stripe_group(
                "stripe.right.bottom",
                bottom_content,
                bottom_max,
                bottom_overflows,
                true,
                view()
                    .child(when(
                        || {
                            dock::tools().any(|tool| {
                                matches!(tool.slot(), Slot::RightBottom | Slot::BottomRight)
                                    && tool.in_stripe()
                            })
                        },
                        divider,
                    ))
                    .child(segment(Slot::RightBottom, focus))
                    .child(segment(Slot::BottomRight, focus))
                    .child(divider())
                    .child(icon(Entry::Survey, None)),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::platform::Os;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use std::sync::atomic::{AtomicBool, Ordering};

    static MORE_FOCUSED: AtomicBool = AtomicBool::new(false);

    pub(super) fn mark_more_focused() {
        MORE_FOCUSED.store(true, Ordering::Release);
    }

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        workspace_shell()
    }

    fn workspace(os: Os) -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.environment.os = os;
        config.viewport = Size::new(px(1160.), px(740.));
        Headless::start(config).expect("tool window bars")
    }

    #[test]
    fn default_rails_separate_groups_and_keep_all_icons_in_view() -> Result<(), String> {
        for os in [Os::MacOs, Os::Windows, Os::Linux] {
            let mut app = workspace(os);
            app.wait_for("id:stripe.more")?;
            let screen = app.screen();
            let bounds = |id: &str| {
                let layout = screen.layout(id)?.ok_or_else(|| format!("missing {id}"))?;
                assert!(!layout.clipped, "{id} was clipped on {os:?}");
                Ok::<_, String>(layout.bounds)
            };
            let left = bounds("id:stripe.left")?;
            let right = bounds("id:stripe.right")?;
            assert_eq!(left.size.width, px(40.));
            assert_eq!(right.size.width, px(40.));
            let more = bounds("id:stripe.more")?;
            let profiler = bounds("id:stripe.tool.tabs.profiler")?;
            assert!(profiler.origin.y.0 - more.origin.y.0 > 120.);
            let terminal = bounds("id:stripe.tool.tabs.terminal")?;
            let problems = bounds("id:stripe.tool.tabs.problems")?;
            let git = bounds("id:stripe.tool.vcs.git")?;
            assert_eq!(problems.origin.y.0 - terminal.origin.y.0, 40.);
            assert_eq!(git.origin.y.0 - problems.origin.y.0, 40.);
            let previewer = bounds("id:stripe.tool.tabs.previewer")?;
            assert!(previewer.origin.x >= right.origin.x);
            let feedback = bounds("id:stripe.tool.maintenance.feedback")?;
            assert!(feedback.origin.x >= right.origin.x);
            let mirror = bounds("id:stripe.tool.device_tools.mirror")?;
            assert!(mirror.origin.x >= left.origin.x);
            assert!(mirror.origin.x + mirror.size.width <= left.origin.x + left.size.width);
            for id in ["tabs.device", "tabs.ohpm"] {
                assert!(screen.layout(&format!("id:stripe.tool.{id}"))?.is_none());
            }
            for id in [
                "source.hierarchy",
                "source.include_hierarchy",
                "tabs.references",
                "plugin_tools.results",
                "migration.title",
                "inspection.linter",
            ] {
                assert!(screen.layout(&format!("id:stripe.tool.{id}"))?.is_none());
            }
        }
        Ok(())
    }

    #[test]
    fn app_analyzer_is_pinned_before_previewer_and_can_be_unpinned() -> Result<(), String> {
        let mut app = workspace(Os::MacOs);
        let icon = "id:stripe.tool.quality.title";
        app.wait_for(icon)?;
        app.wait_for("id:stripe.tool.tabs.previewer")?;
        let analyzer = app.screen().layout(icon)?.unwrap().bounds;
        let previewer = app
            .screen()
            .layout("id:stripe.tool.tabs.previewer")?
            .unwrap()
            .bounds;
        assert!(analyzer.origin.y < previewer.origin.y);
        app.right_click("AppAnalyzer")?;
        app.wait_for("从侧栏移除")?;
        app.press("从侧栏移除")?;
        app.wait_for_gone(icon, Duration::from_secs(1))?;
        app.press("id:stripe.more")?;
        app.type_text("id:stripe.search", "AppAnalyzer")?;
        app.wait_for("id:stripe.open.quality.title")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:stripe.search", Duration::from_secs(1))?;
        assert!(app.screen().layout(icon)?.is_none());
        Ok(())
    }

    #[component]
    fn FeedbackHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        view()
            .size_full()
            .flex_col()
            .child(workspace_shell())
            .child(crate::maintenance::notice_window())
    }

    fn feedback_workspace() -> Headless {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<FeedbackHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        Headless::start(config).expect("feedback tool window")
    }

    #[test]
    fn right_stripe_feedback_entry_opens_preparation_and_escape_returns() -> Result<(), String> {
        let mut app = feedback_workspace();
        let icon = "id:stripe.tool.maintenance.feedback";
        app.wait_for(icon)?;
        let right = app
            .screen()
            .layout("id:stripe.right")?
            .ok_or_else(|| "missing right stripe".to_owned())?
            .bounds;
        let layout = app
            .screen()
            .layout(icon)?
            .ok_or_else(|| "missing feedback icon".to_owned())?;
        assert!(layout.bounds.origin.x >= right.origin.x);
        assert!(!layout.clipped);
        app.press("Feedback")?;
        app.wait_for("Open Draft on GitHub")?;
        app.wait_for("text:/No logs, attachments or crash reports are added/")?;
        app.press_key("escape")?;
        app.wait_for_gone("Open Draft on GitHub", Duration::from_secs(1))?;
        app.wait_for("id:stripe.right")
    }

    #[test]
    fn right_stripe_feedback_stays_omitted_from_more_tools_and_opens_with_escape_return()
    -> Result<(), String> {
        let mut app = feedback_workspace();
        app.wait_for("id:stripe.tool.maintenance.feedback")?;
        app.wait_for("id:stripe.more")?;
        app.press("id:stripe.more")?;
        app.wait_for("id:stripe.search")?;
        app.type_text("id:stripe.search", "feedback")?;
        app.wait_for("No matching tool windows")?;
        assert!(
            app.screen()
                .layout("id:stripe.open.maintenance.feedback")?
                .is_none()
        );
        assert!(
            app.screen()
                .layout("id:stripe.pin.maintenance.feedback")?
                .is_none()
        );
        app.press_key("escape")?;
        app.wait_for_gone("id:stripe.search", Duration::from_secs(1))?;
        app.press("Feedback")?;
        app.wait_for("Open Draft on GitHub")?;
        app.press("Cancel")?;
        app.wait_for_gone("Open Draft on GitHub", Duration::from_secs(1))?;
        app.wait_for("id:stripe.right")
    }

    #[test]
    fn independent_windows_are_available_from_more_and_can_be_pinned() -> Result<(), String> {
        let mut app = workspace(Os::MacOs);
        app.wait_for("id:stripe.more")?;
        for (key, label) in [
            ("tabs.device", "设备"),
            ("tabs.ohpm", "OHPM 索引"),
            ("kit.partner", "合作伙伴 SDK"),
        ] {
            let open = format!("id:stripe.open.{key}");
            let icon = format!("id:stripe.tool.{key}");
            let pin = format!("id:stripe.pin.{key}");
            assert!(app.screen().layout(&icon)?.is_none());
            app.press("id:stripe.more")?;
            app.type_text("id:stripe.search", key)?;
            app.wait_for(&open)?;
            app.press(&pin)?;
            app.wait_for_gone(&open, Duration::from_secs(1))?;
            app.press_key("escape")?;
            app.wait_for_gone("id:stripe.search", Duration::from_secs(1))?;
            app.wait_for(&icon)?;
            app.right_click(&format!("{icon} >> {label}"))?;
            app.wait_for("从工具栏取消固定")?;
            app.press("从工具栏取消固定")?;
            app.wait_for_gone(&icon, Duration::from_secs(1))?;
            app.press("id:stripe.more")?;
            app.type_text("id:stripe.search", key)?;
            app.wait_for(&open)?;
            app.press_key("escape")?;
            app.wait_for_gone("id:stripe.search", Duration::from_secs(1))?;
        }
        Ok(())
    }

    #[test]
    fn more_tools_searches_unmounted_panels_in_both_languages() -> Result<(), String> {
        let mut app = workspace(Os::MacOs);
        app.wait_for("id:stripe.more")?;
        app.press("id:stripe.more")?;
        app.type_text("id:stripe.search", "hierarchy")?;
        app.wait_for("id:stripe.open.source.hierarchy")?;
        app.wait_for("id:stripe.open.source.include_hierarchy")?;
        assert!(
            app.screen()
                .layout("id:stripe.open.tabs.project")?
                .is_none()
        );
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:stripe.search", Duration::from_secs(1))?;
        app.wait_for("id:stripe.tool.source.include_hierarchy")?;
        app.press("id:stripe.more")?;
        app.type_text("id:stripe.search", "插件结果")?;
        app.press("id:stripe.open.plugin_tools.results")?;
        app.wait_for("id:stripe.tool.plugin_tools.results")?;
        app.press("id:stripe.more")?;
        app.type_text("id:stripe.search", "no-such-panel")?;
        app.wait_for("无匹配的工具窗口")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:stripe.search", Duration::from_secs(1))
    }

    #[component]
    fn ProjectHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        workspace_shell()
    }

    #[test]
    fn clicking_a_result_changes_the_owning_project_after_the_popover_closes() -> Result<(), String>
    {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ProjectHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("project tool windows");
        app.wait_for("id:stripe.more")?;
        app.press("id:stripe.more")?;
        app.press("id:stripe.open.todo.title")?;
        app.wait_for_gone("id:stripe.search", Duration::from_secs(1))?;
        app.wait_for("id:stripe.tool.todo.title")?;
        app.wait_for("id:todo.filter")?;
        app.press("id:stripe.tool.tabs.debug >> 调试")?;
        app.wait_for_gone("id:todo.filter", Duration::from_secs(1))?;
        app.wait_for("id:stripe.tool.todo.title")?;
        app.right_click("id:stripe.tool.todo.title >> TODO")?;
        app.wait_for("从侧栏移除")?;
        app.press("从侧栏移除")?;
        app.wait_for_gone("id:stripe.tool.todo.title", Duration::from_secs(1))?;
        app.press("id:stripe.more")?;
        app.type_text("id:stripe.search", "todo")?;
        app.press("id:stripe.open.todo.title")?;
        app.wait_for("id:todo.filter")
    }

    fn drag_icon_to(app: &mut Headless, source: &str, x: f32, y: f32) -> Result<(), String> {
        let bounds = app
            .screen()
            .layout(source)?
            .ok_or_else(|| format!("missing {source}"))?
            .bounds;
        let center_x = bounds.origin.x.0 + bounds.size.width.0 / 2.;
        let center_y = bounds.origin.y.0 + bounds.size.height.0 / 2.;
        app.drag(
            source,
            nsh_core::geometry::point(px(x - center_x), px(y - center_y)),
            Default::default(),
        )
    }

    #[test]
    fn dragging_stripe_tools_splits_the_left_edge_and_docks_on_the_bottom() -> Result<(), String> {
        let mut app = workspace(Os::MacOs);
        app.wait_for("id:stripe.more")?;
        app.wait_for("id:dock.LeftTop")?;

        let left = app.screen().layout("id:workspace-left")?.unwrap().bounds;
        drag_icon_to(
            &mut app,
            "id:stripe.tool.tabs.structure",
            left.origin.x.0 + left.size.width.0 * 0.5,
            left.origin.y.0 + left.size.height.0 * 0.75,
        )?;
        app.wait_for("id:dock.LeftBottom")?;
        app.wait_for("id:dock.LeftTop")?;
        let top = app.screen().layout("id:dock.LeftTop")?.unwrap().bounds;
        let bottom = app.screen().layout("id:dock.LeftBottom")?.unwrap().bounds;
        assert!(top.size.height.0 > 80. && bottom.size.height.0 > 80.);
        assert!(top.bottom().0 <= bottom.top().0 + 2.);

        app.press("id:stripe.tool.tabs.terminal >> 终端")?;
        app.wait_for("id:dock.BottomLeft")?;
        let dock = app.screen().layout("id:workspace-dock")?.unwrap().bounds;
        drag_icon_to(
            &mut app,
            "id:stripe.tool.tabs.previewer",
            dock.origin.x.0 + dock.size.width.0 * 0.75,
            dock.origin.y.0 + dock.size.height.0 * 0.5,
        )?;
        app.wait_for("id:dock.BottomRight")?;
        app.wait_for("刷新预览")?;
        let left_bottom = app.screen().layout("id:dock.BottomLeft")?.unwrap().bounds;
        let right_bottom = app.screen().layout("id:dock.BottomRight")?.unwrap().bounds;
        assert!(left_bottom.size.width.0 > 100. && right_bottom.size.width.0 > 100.);
        assert!(left_bottom.origin.x.0 + left_bottom.size.width.0 <= right_bottom.origin.x.0 + 2.);
        Ok(())
    }

    #[component]
    fn OrderHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        view()
            .size_full()
            .flex_col()
            .child(workspace_shell())
            .child(
                text(move || {
                    store::dock::slot_tools(Slot::LeftTop)
                        .into_iter()
                        .map(|tool| tool.key())
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .test_id("dock-order"),
            )
    }

    #[test]
    fn dragging_stripe_icons_reorders_them_and_tracks_dock_order() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<OrderHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("ordered stripes");
        app.wait_for("tabs.project,programming_agent.title,tabs.structure,tabs.ohpm_index")?;
        let project = app
            .screen()
            .layout("id:stripe.tool.tabs.project")?
            .unwrap()
            .bounds;
        drag_icon_to(
            &mut app,
            "id:stripe.tool.tabs.structure",
            project.origin.x.0 + project.size.width.0 * 0.5,
            project.origin.y.0 + project.size.height.0 * 0.25,
        )?;
        app.wait_for("tabs.structure,tabs.project,programming_agent.title,tabs.ohpm_index")?;
        Ok(())
    }

    const SURVEY: &str = "https://survey.example.test/ide?channel=desktop";

    #[component]
    fn SurveyHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        crate::plugins::initialize();
        crate::store::quick_preference(|prefs| {
            prefs.maintenance.satisfaction_survey_url = Some(SURVEY.into());
        });
        let mut keys = open_deveco_core::KeymapSettings::default();
        keys.overrides
            .entry(keys.preset)
            .or_default()
            .insert("maintenance.survey".into(), "ctrl+alt+6".into());
        crate::workbench::apply_keymap(keys);
        view()
            .size_full()
            .flex_col()
            .child(workspace_shell())
            .child(crate::maintenance::survey_window())
    }

    #[component]
    fn UnconfiguredSurveyHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        view()
            .size_full()
            .flex_col()
            .child(workspace_shell())
            .child(crate::maintenance::survey_window())
    }

    #[test]
    fn satisfaction_survey_reaches_right_stripe_and_keyboard_entry() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SurveyHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("survey workspace");
        app.wait_for("id:stripe.tool.maintenance.survey")?;
        let rail = app.screen().layout("id:stripe.right")?.unwrap().bounds;
        let entry = app
            .screen()
            .layout("id:stripe.tool.maintenance.survey")?
            .unwrap()
            .bounds;
        assert!(entry.origin.x >= rail.origin.x);
        assert!(entry.right() <= rail.right());
        app.press("满意度调查")?;
        app.wait_for("id:survey.confirm")?;
        assert!(app.screen().opened_urls().is_empty());
        app.press_key("escape")?;
        app.wait_for_gone("id:survey.confirm", Duration::from_secs(1))?;
        app.press_key("ctrl+alt+6")?;
        app.wait_for("id:survey.confirm")?;
        assert!(app.screen().opened_urls().is_empty());
        app.press("取消")?;
        app.wait_for_gone("id:survey.confirm", Duration::from_secs(1))?;
        app.press("id:stripe.more")?;
        app.type_text("id:stripe.search", "satisfaction")?;
        app.wait_for("无匹配的工具窗口")?;
        assert_eq!(app.screen().count("id:stripe.open.maintenance.survey")?, 0);
        assert_eq!(app.screen().count("id:stripe.pin.maintenance.survey")?, 0);
        app.press_key("escape")?;
        app.wait_for_gone("id:stripe.search", Duration::from_secs(1))?;
        app.press_key("ctrl+alt+6")?;
        app.wait_for("id:survey.confirm")?;
        assert!(app.screen().opened_urls().is_empty());
        app.press("id:survey.confirm")?;
        app.wait_for_gone("id:survey.confirm", Duration::from_secs(1))?;
        assert_eq!(app.screen().opened_urls(), [SURVEY]);
        Ok(())
    }

    #[component]
    fn ApplicationAgentHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        view().size_full().flex_col().child(workspace_shell())
    }

    #[test]
    fn application_agent_right_stripe_entry_shows_first_use_agreement_and_returns()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ApplicationAgentHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("application agent workspace");
        app.wait_for("id:stripe.tool.application_agent.title")?;
        let rail = app.screen().layout("id:stripe.right")?.unwrap().bounds;
        let entry = app
            .screen()
            .layout("id:stripe.tool.application_agent.title")?
            .unwrap()
            .bounds;
        assert!(entry.origin.x >= rail.origin.x);
        assert!(entry.right() <= rail.right());

        app.press("Application Agent")?;
        app.wait_for("id:application-agent-panel")?;
        app.wait_for("id:application-agent-agreement")?;
        app.wait_for("id:application-agent-decline")?;
        app.wait_for("id:application-agent-accept")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:application-agent-panel", Duration::from_secs(1))?;

        app.right_click("id:stripe.tool.application_agent.title >> Application Agent")?;
        app.wait_for("Remove from Sidebar")?;
        app.press("Remove from Sidebar")?;
        app.wait_for_gone(
            "id:stripe.tool.application_agent.title",
            Duration::from_secs(1),
        )?;
        app.press("id:stripe.more")?;
        app.type_text("id:stripe.search", "Application Agent")?;
        app.wait_for("id:stripe.open.application_agent.title")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:stripe.search", Duration::from_secs(1))?;
        app.wait_for("id:application-agent-panel")?;
        app.wait_for("id:application-agent-agreement")?;
        app.press("id:application-agent-accept")?;
        app.wait_for("id:application-agent-state-unavailable")?;
        Ok(())
    }

    #[component]
    fn ProgrammingAgentHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::update_active_content("unsaved".into());
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || match store::dock::active_tool() {
                    Some(tool) => format!("Active tool {}", tool.key()),
                    None => "Active tool none".to_owned(),
                })
                .test_id("active-tool-state"),
            )
            .child(text(|| {
                format!(
                    "{:?} {:?} {} {}",
                    store::open_tabs(),
                    store::active_file_index(),
                    store::is_tab_dirty(0),
                    store::active_content()
                )
            }))
            .child(workspace_shell())
    }

    #[test]
    fn programming_agent_left_stripe_entry_is_independent_pinnable_and_keyboard_accessible()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ProgrammingAgentHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("programming agent workspace");
        app.wait_for("id:stripe.tool.programming_agent.title")?;
        app.wait_for("id:stripe.tool.ai.title")?;
        let left = app.screen().layout("id:stripe.left")?.unwrap().bounds;
        let right = app.screen().layout("id:stripe.right")?.unwrap().bounds;
        let entry = app
            .screen()
            .layout("id:stripe.tool.programming_agent.title")?
            .unwrap()
            .bounds;
        let assistant = app
            .screen()
            .layout("id:stripe.tool.ai.title")?
            .unwrap()
            .bounds;
        assert!(entry.origin.x >= left.origin.x);
        assert!(entry.right() <= left.right());
        assert!(assistant.origin.x >= right.origin.x);
        assert!(assistant.right() <= right.right());
        assert!(entry.origin.x < assistant.origin.x);

        // Keyboard activation marks the left task view active; Escape declines
        // the first-use agreement and returns focus to the editor.
        app.wait_for("Active tool none")?;
        app.press_key("alt+3")?;
        app.wait_for("id:programming-agent-panel")?;
        app.wait_for("id:programming-agent-agreement")?;
        app.wait_for("id:programming-agent-decline")?;
        app.wait_for("id:programming-agent-accept")?;
        app.wait_for("Active tool programming_agent.title")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:programming-agent-panel", Duration::from_secs(1))?;
        app.wait_for("Active tool none")?;
        app.press_key("x")?;
        app.wait_for("[0, 1] Some(0) true xunsaved")?;

        // Unpin from the stripe, then pin and reopen from More Tool Windows.
        app.right_click("Programming Agent")?;
        app.wait_for("Unpin from Toolbar")?;
        app.press("Unpin from Toolbar")?;
        app.wait_for_gone(
            "id:stripe.tool.programming_agent.title",
            Duration::from_secs(1),
        )?;
        app.press("id:stripe.more")?;
        app.type_text("id:stripe.search", "Programming Agent")?;
        app.wait_for("id:stripe.open.programming_agent.title")?;
        app.press("id:stripe.pin.programming_agent.title")?;
        app.wait_for_gone(
            "id:stripe.open.programming_agent.title",
            Duration::from_secs(1),
        )?;
        app.press_key("escape")?;
        app.wait_for_gone("id:stripe.search", Duration::from_secs(1))?;
        app.wait_for("id:stripe.tool.programming_agent.title")?;
        app.press("id:stripe.tool.programming_agent.title >> Programming Agent")?;
        app.wait_for("id:programming-agent-panel")?;
        app.wait_for("id:programming-agent-agreement")?;
        app.press("id:programming-agent-accept")?;
        app.wait_for("id:programming-agent-state-unavailable")?;
        Ok(())
    }

    #[test]
    fn unconfigured_survey_explains_unavailable_from_the_right_stripe() -> Result<(), String> {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<UnconfiguredSurveyHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("unconfigured survey workspace");
        app.wait_for("id:stripe.tool.maintenance.survey")?;
        app.press("满意度调查")?;
        app.wait_for("text:/未配置满意度调查/")?;
        assert_eq!(app.screen().count("id:survey.confirm")?, 0);
        assert!(app.screen().opened_urls().is_empty());
        app.press_key("escape")?;
        app.wait_for_gone("id:survey.message", Duration::from_secs(1))?;
        assert!(app.screen().opened_urls().is_empty());
        Ok(())
    }

    #[test]
    fn context_menu_moves_a_tool_to_the_secondary_bottom_group() -> Result<(), String> {
        let mut app = workspace(Os::MacOs);
        let button = "id:stripe.tool.tabs.previewer";
        app.wait_for(button)?;
        let before = app.screen().layout(button)?.unwrap().bounds;
        app.right_click("预览器")?;
        app.wait_for("视图模式")?;
        app.wait_for("从侧栏移除")?;
        app.press("移动至")?;
        for label in ["左上", "左下", "底部左侧", "底部右侧", "右下", "右上"] {
            app.wait_for(label)?;
        }
        app.press("底部右侧")?;
        app.wait_for("刷新预览")?;
        let after = app.screen().layout(button)?.unwrap().bounds;
        assert_eq!(after.origin.x, before.origin.x);
        assert!(after.origin.y > before.origin.y);
        Ok(())
    }

    #[test]
    fn allocate_stripe_budgets_balances_overflow_without_starving_short_sections() {
        assert_eq!(allocate_stripe_budgets(600.0, 160.0, 200.0), (160.0, 200.0));
        assert_eq!(allocate_stripe_budgets(400.0, 600.0, 80.0), (320.0, 80.0));
        assert_eq!(allocate_stripe_budgets(400.0, 80.0, 600.0), (80.0, 320.0));
        assert_eq!(allocate_stripe_budgets(400.0, 600.0, 600.0), (200.0, 200.0));
        assert_eq!(allocate_stripe_budgets(0.0, 100.0, 100.0), (0.0, 0.0));
    }

    #[component]
    fn OverflowHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        untracked(|| {
            use RightPanelTab as R;
            let left_top = [
                Tool::Left(LeftToolTab::Project),
                Tool::Left(LeftToolTab::ProgrammingAgent),
                Tool::Left(LeftToolTab::OhpmIndex),
                Tool::Left(LeftToolTab::Bookmarks),
                Tool::Left(LeftToolTab::Resource),
                Tool::Left(LeftToolTab::Structure),
                Tool::Left(LeftToolTab::Search),
                Tool::Bottom(BottomTab::Reports),
                Tool::Bottom(BottomTab::References),
                Tool::Bottom(BottomTab::Tests),
                Tool::Bottom(BottomTab::Find),
                Tool::Bottom(BottomTab::Todo),
            ];
            let bottom_left = [
                Tool::Bottom(BottomTab::Problems),
                Tool::Bottom(BottomTab::Terminal),
                Tool::Bottom(BottomTab::BuildOutput),
                Tool::Bottom(BottomTab::Run),
                Tool::Bottom(BottomTab::Debug),
                Tool::Bottom(BottomTab::Profiler),
                Tool::Bottom(BottomTab::HiLog),
                Tool::Bottom(BottomTab::CodeLinter),
            ];
            let right_top = [
                Tool::Right(R::Previewer),
                Tool::Right(R::QuickStart),
                Tool::Right(R::Kits),
                Tool::Right(R::Hvigor),
                Tool::Right(R::Documentation),
                Tool::Right(R::ApiReference),
                Tool::Right(R::Hierarchy),
                Tool::Right(R::IncludeHierarchy),
                Tool::Right(R::AppAnalyzer),
                Tool::Right(R::Notifications),
            ];
            let right_bottom = [
                Tool::Right(R::Assistant),
                Tool::Right(R::ApplicationAgent),
                Tool::Right(R::Database),
                Tool::Right(R::DeviceFiles),
                Tool::Right(R::GraphicsProfiler),
                Tool::Right(R::Simulator),
                Tool::Bottom(BottomTab::Inspector),
                Tool::Bottom(BottomTab::Operation),
            ];
            for (slot, list) in [
                (Slot::LeftTop, left_top.as_slice()),
                (Slot::BottomLeft, bottom_left.as_slice()),
                (Slot::RightTop, right_top.as_slice()),
                (Slot::RightBottom, right_bottom.as_slice()),
            ] {
                for &tool in list {
                    tool.move_to(slot);
                    if !store::stripe_tool_pinned(tool.key()) {
                        store::toggle_stripe_pin(tool.key());
                    }
                }
            }
            for tool in dock::tools() {
                if tool.visible() {
                    tool.toggle();
                }
            }
            let ui_gen = Tool::Bottom(BottomTab::UiGeneration);
            ui_gen.move_to(Slot::LeftTop);
            ui_gen.remove();
        });
        workspace_shell()
    }

    fn wait_visible_in_container(
        app: &mut Headless,
        item: &str,
        container: &str,
    ) -> Result<(), String> {
        app.wait_until(
            &format!("{item} visible inside {container}"),
            Duration::from_secs(2),
            |screen| {
                let Ok(Some(item_layout)) = screen.layout(item) else {
                    return false;
                };
                let Ok(Some(box_layout)) = screen.layout(container) else {
                    return false;
                };
                !item_layout.hidden
                    && !item_layout.clipped
                    && item_layout.bounds.top() >= box_layout.bounds.top() - px(1.)
                    && item_layout.bounds.bottom() <= box_layout.bounds.bottom() + px(1.)
            },
        )
    }

    #[test]
    fn overflowing_left_and_right_stripes_stay_scrollable_and_keep_more_tools_reachable()
    -> Result<(), String> {
        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<OverflowHarness>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1160.), px(440.));
            let mut app = Headless::start(config).expect("overflowing stripes");
            app.wait_for("id:stripe.more")?;

            // Top-first icons and More Tools are unclipped and non-overlapping when overflowing.
            wait_visible_in_container(&mut app, "id:stripe.more", "id:stripe.left")?;
            wait_visible_in_container(
                &mut app,
                "id:stripe.tool.tabs.project",
                "id:stripe.left.top",
            )?;
            wait_visible_in_container(
                &mut app,
                "id:stripe.tool.tabs.previewer",
                "id:stripe.right.top",
            )?;
            let left_top = app.screen().layout("id:stripe.left.top")?.unwrap().bounds;
            let left_bottom = app
                .screen()
                .layout("id:stripe.left.bottom")?
                .unwrap()
                .bounds;
            let more = app.screen().layout("id:stripe.more")?.unwrap().bounds;
            assert!(left_top.bottom() <= more.top() + px(1.));
            assert!(more.bottom() <= left_bottom.top() + px(1.));

            // More Tools opens cleanly on a short window without clipping its chooser popup.
            app.press("id:stripe.more")?;
            app.wait_for("id:stripe.search")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:stripe.search", Duration::from_secs(1))?;

            // Scroll each overflowing stripe section down to reach its final tool/item.
            let initial_clipped = [
                ("id:stripe.left.top", "id:stripe.tool.todo.title"),
                ("id:stripe.left.bottom", "id:stripe.tool.inspection.linter"),
                ("id:stripe.right.top", "id:stripe.tool.maintenance.feedback"),
                ("id:stripe.right.bottom", "id:stripe.tool.cloud.analyzer"),
                (
                    "id:stripe.right.bottom",
                    "id:stripe.tool.maintenance.survey",
                ),
            ];
            for (container, target) in initial_clipped {
                assert!(
                    app.screen().layout(target)?.is_some_and(|l| l.clipped),
                    "expected {target} to start scrolled past {container} on 440px viewport"
                );
            }
            for (container, targets) in [
                (
                    "id:stripe.left.top",
                    ["id:stripe.tool.todo.title"].as_slice(),
                ),
                (
                    "id:stripe.left.bottom",
                    ["id:stripe.tool.inspection.linter"].as_slice(),
                ),
                (
                    "id:stripe.right.top",
                    ["id:stripe.tool.maintenance.feedback"].as_slice(),
                ),
                (
                    "id:stripe.right.bottom",
                    [
                        "id:stripe.tool.cloud.analyzer",
                        "id:stripe.tool.maintenance.survey",
                    ]
                    .as_slice(),
                ),
            ] {
                app.scroll(container, px(1200.))?;
                for &target in targets {
                    wait_visible_in_container(&mut app, target, container)?;
                }
            }

            // More Tools remains visible and unclipped even after scrolling top & bottom groups.
            wait_visible_in_container(&mut app, "id:stripe.more", "id:stripe.left")?;
        }
        Ok(())
    }

    #[test]
    fn stripe_keyboard_focus_zoom_and_height_restore_reveal_selected_item_without_overlap()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<OverflowHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(420.));
        let mut app = Headless::start(config).expect("stripe keyboard and resize");
        app.wait_for("id:stripe.more")?;
        wait_visible_in_container(
            &mut app,
            "id:stripe.tool.tabs.project",
            "id:stripe.left.top",
        )?;
        assert!(
            app.screen()
                .layout("id:stripe.tool.todo.title")?
                .is_some_and(|l| l.clipped)
        );

        // Selecting an off-screen tool from More Tools opens it and reveals its stripe icon.
        app.press("id:stripe.more")?;
        app.type_text("id:stripe.search", "ui generation")?;
        app.wait_for("id:stripe.open.ui_generation.title")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:stripe.search", Duration::from_secs(1))?;
        app.wait_for("id:ui-generation-panel")?;
        wait_visible_in_container(
            &mut app,
            "id:stripe.tool.ui_generation.title",
            "id:stripe.left.top",
        )?;

        // Move keyboard focus onto More Tools, keep UI Generation scrolled off-screen, then Shift+Tab into LeftTop's last item.
        MORE_FOCUSED.store(false, Ordering::Release);
        for _ in 0..80 {
            app.press_key("tab")?;
            if MORE_FOCUSED.load(Ordering::Acquire) {
                break;
            }
        }
        assert!(
            MORE_FOCUSED.load(Ordering::Acquire),
            "expected Tab traversal to focus id:stripe.more"
        );
        app.scroll("id:stripe.left.top", px(-1200.))?;
        wait_visible_in_container(
            &mut app,
            "id:stripe.tool.tabs.project",
            "id:stripe.left.top",
        )?;
        assert!(
            app.screen()
                .layout("id:stripe.tool.ui_generation.title")?
                .is_some_and(|l| l.clipped)
        );
        app.press_key("shift+tab")?;
        wait_visible_in_container(
            &mut app,
            "id:stripe.tool.ui_generation.title",
            "id:stripe.left.top",
        )?;

        // Zoom interface scale up: top, More Tools, and bottom stay cleanly separated without overlap.
        app.set_environment("zoom in", |env| env.ui_scale = 1.35)?;
        wait_visible_in_container(&mut app, "id:stripe.more", "id:stripe.left")?;
        let left_top = app.screen().layout("id:stripe.left.top")?.unwrap().bounds;
        let left_bottom = app
            .screen()
            .layout("id:stripe.left.bottom")?
            .unwrap()
            .bounds;
        let more = app.screen().layout("id:stripe.more")?.unwrap().bounds;
        assert!(left_top.bottom() <= more.top() + px(1.));
        assert!(more.bottom() <= left_bottom.top() + px(1.));
        let right_top = app.screen().layout("id:stripe.right.top")?.unwrap().bounds;
        let right_bottom = app
            .screen()
            .layout("id:stripe.right.bottom")?
            .unwrap()
            .bounds;
        assert!(right_top.bottom() <= right_bottom.top() + px(1.));

        // Restore zoom and tall window height: gap expands cleanly and all icons fit unclipped.
        app.set_environment("restore zoom", |env| env.ui_scale = 1.0)?;
        // Return scroll offset to 0 before growing past overflow: nsh-testing runs `pull_back` on
        // `MountItem::Frame` before `resize_anchor`'s negative `ScrollBy` in the same batch.
        app.scroll("id:stripe.left.top", px(-1200.))?;
        app.set_viewport(Size::new(px(1160.), px(1080.)))?;
        wait_visible_in_container(
            &mut app,
            "id:stripe.tool.tabs.project",
            "id:stripe.left.top",
        )?;
        wait_visible_in_container(
            &mut app,
            "id:stripe.tool.ui_generation.title",
            "id:stripe.left.top",
        )?;
        wait_visible_in_container(
            &mut app,
            "id:stripe.tool.inspection.linter",
            "id:stripe.left.bottom",
        )?;
        wait_visible_in_container(
            &mut app,
            "id:stripe.tool.maintenance.survey",
            "id:stripe.right.bottom",
        )?;
        let left_bottom = app
            .screen()
            .layout("id:stripe.left.bottom")?
            .unwrap()
            .bounds;
        let more = app.screen().layout("id:stripe.more")?.unwrap().bounds;
        assert!(left_bottom.top() - more.bottom() > px(40.));
        Ok(())
    }

    #[component]
    fn AllResidentHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        crate::plugins::initialize();
        untracked(|| {
            for entry in search("") {
                let key = entry.key();
                if entry.pinnable() && !store::stripe_tool_pinned(key) {
                    store::toggle_stripe_pin(key);
                }
            }
        });
        workspace_shell()
    }

    fn tab_to_more_tools(app: &mut Headless) -> Result<(), String> {
        MORE_FOCUSED.store(false, Ordering::Release);
        for _ in 0..80 {
            app.press_key("tab")?;
            if MORE_FOCUSED.load(Ordering::Acquire) {
                return Ok(());
            }
        }
        Err("expected Tab traversal to focus id:stripe.more".to_owned())
    }

    fn escape_more_tools_returns_focus(app: &mut Headless) -> Result<(), String> {
        MORE_FOCUSED.store(false, Ordering::Release);
        app.press_key("escape")?;
        app.wait_for_gone("id:stripe.search", Duration::from_secs(1))?;
        app.wait_until(
            "focus returns to id:stripe.more after Escape",
            Duration::from_secs(1),
            |_| MORE_FOCUSED.load(Ordering::Acquire),
        )
    }

    #[test]
    fn more_tools_excludes_resident_tools_and_updates_across_open_hide_remove_and_reset()
    -> Result<(), String> {
        let timeout = Duration::from_secs(1);
        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<ProjectHarness>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1160.), px(740.));
            let mut app = Headless::start(config).expect("more tools residency lifecycle");

            app.wait_for("id:stripe.more")?;
            app.wait_for("id:stripe.tool.tabs.project")?;
            app.wait_for("id:stripe.tool.tabs.previewer")?;
            assert!(
                app.screen()
                    .layout("id:stripe.tool.tabs.bookmarks")?
                    .is_none()
            );

            // Keyboard entry to More Tool Windows: only non-resident items appear and Bookmarks leads.
            tab_to_more_tools(&mut app)?;
            app.press_key("enter")?;
            app.wait_for("id:stripe.search")?;
            for resident in [
                "id:stripe.open.tabs.project",
                "id:stripe.open.tabs.structure",
                "id:stripe.open.tabs.previewer",
                "id:stripe.open.maintenance.feedback",
                "id:stripe.open.maintenance.survey",
            ] {
                assert!(
                    app.screen().layout(resident)?.is_none(),
                    "unexpected resident candidate {resident} on {scheme:?}"
                );
            }
            app.wait_for("id:stripe.open.tabs.bookmarks")?;
            app.wait_for("id:stripe.open.tabs.resource")?;
            let bookmarks_y = app
                .screen()
                .layout("id:stripe.open.tabs.bookmarks")?
                .unwrap()
                .bounds
                .origin
                .y;
            let resource_y = app
                .screen()
                .layout("id:stripe.open.tabs.resource")?
                .unwrap()
                .bounds
                .origin
                .y;
            assert!(bookmarks_y < resource_y);
            escape_more_tools_returns_focus(&mut app)?;

            // Transition 1: first open Bookmarks from More Tools -> becomes resident and leaves More.
            app.press_key("enter")?;
            app.wait_for("id:stripe.open.tabs.bookmarks")?;
            app.press_key("enter")?;
            app.wait_for_gone("id:stripe.search", timeout)?;
            app.wait_for("id:bookmarks.panel")?;
            app.wait_for("id:stripe.tool.tabs.bookmarks")?;

            app.press("id:stripe.more")?;
            app.wait_for("id:stripe.open.tabs.resource")?;
            assert!(
                app.screen()
                    .layout("id:stripe.open.tabs.bookmarks")?
                    .is_none()
            );
            app.type_text("id:stripe.search", "bookmarks")?;
            app.wait_for("无匹配的工具窗口")?;
            escape_more_tools_returns_focus(&mut app)?;

            // Transition 2: hide Bookmarks -> icon stays on sidebar and remains omitted from More.
            app.press("id:stripe.tool.tabs.bookmarks >> 书签")?;
            app.wait_for_gone("id:bookmarks.panel", timeout)?;
            app.wait_for("id:stripe.tool.tabs.bookmarks")?;
            app.press("id:stripe.more")?;
            app.wait_for("id:stripe.open.tabs.resource")?;
            assert!(
                app.screen()
                    .layout("id:stripe.open.tabs.bookmarks")?
                    .is_none()
            );
            app.type_text("id:stripe.search", "bookmarks")?;
            app.wait_for("无匹配的工具窗口")?;
            escape_more_tools_returns_focus(&mut app)?;

            // Transition 3: remove from sidebar -> Bookmarks and Previewer reappear in More.
            app.right_click("id:stripe.tool.tabs.bookmarks >> 书签")?;
            app.wait_for("从侧栏移除")?;
            app.press("从侧栏移除")?;
            app.wait_for_gone("id:stripe.tool.tabs.bookmarks", timeout)?;
            app.right_click("id:stripe.tool.tabs.previewer >> 预览器")?;
            app.wait_for("从侧栏移除")?;
            app.press("从侧栏移除")?;
            app.wait_for_gone("id:stripe.tool.tabs.previewer", timeout)?;

            app.press("id:stripe.more")?;
            app.wait_for("id:stripe.open.tabs.bookmarks")?;
            app.wait_for("id:stripe.open.tabs.previewer")?;
            app.type_text("id:stripe.search", "bookmarks")?;
            app.wait_for("id:stripe.open.tabs.bookmarks")?;
            escape_more_tools_returns_focus(&mut app)?;

            // Transition 4: open + hide Resource (recent resident) and reset defaults inside More.
            app.press("id:stripe.more")?;
            app.type_text("id:stripe.search", "resource")?;
            app.wait_for("id:stripe.open.tabs.resource")?;
            app.press_key("enter")?;
            app.wait_for_gone("id:stripe.search", timeout)?;
            app.wait_for("id:stripe.tool.tabs.resource")?;
            app.press("id:stripe.tool.tabs.resource >> 资源 ($r)")?;
            app.wait_for("id:stripe.tool.tabs.resource")?;

            app.press("id:stripe.more")?;
            app.wait_for("id:stripe.open.tabs.previewer")?;
            assert!(
                app.screen()
                    .layout("id:stripe.open.tabs.resource")?
                    .is_none()
            );
            app.press("id:stripe.reset")?;
            app.wait_for("id:stripe.open.tabs.resource")?;
            app.wait_for_gone("id:stripe.open.tabs.previewer", timeout)?;
            app.wait_for_gone("id:stripe.tool.tabs.resource", timeout)?;
            app.wait_for("id:stripe.tool.tabs.previewer")?;
            escape_more_tools_returns_focus(&mut app)?;
        }
        Ok(())
    }

    #[test]
    fn more_tools_filtered_keyboard_selection_stays_aligned_with_visible_candidates()
    -> Result<(), String> {
        let timeout = Duration::from_secs(1);
        let mut app = workspace(Os::MacOs);
        app.wait_for("id:stripe.more")?;

        // Pinning the preceding row shrinks results from 2 to 1 without clearing the filter:
        // selection must clamp from index 1 to 0 so Enter activates Include Hierarchy.
        app.press("id:stripe.more")?;
        app.type_text("id:stripe.search", "hierarchy")?;
        app.wait_for("id:stripe.open.source.hierarchy")?;
        app.wait_for("id:stripe.open.source.include_hierarchy")?;
        app.press_key("down")?;
        app.press("id:stripe.pin.source.hierarchy")?;
        app.wait_for_gone("id:stripe.open.source.hierarchy", timeout)?;
        app.press_key("enter")?;
        app.wait_for_gone("id:stripe.search", timeout)?;
        app.wait_for("id:stripe.tool.source.include_hierarchy")?;

        // Hiding Include Hierarchy leaves it temporarily resident; Reset clears both the
        // pin on Hierarchy and the temporary residency on Include Hierarchy.
        app.press("id:stripe.tool.source.include_hierarchy >> C++ 头文件层次结构")?;
        app.wait_for_gone("text:/导航 → 包含层次结构/", timeout)?;
        app.press("id:stripe.more")?;
        app.press("id:stripe.reset")?;
        app.wait_for("id:stripe.open.source.hierarchy")?;
        app.wait_for("id:stripe.open.source.include_hierarchy")?;
        app.type_text("id:stripe.search", "hierarchy")?;
        app.wait_for("id:stripe.open.source.hierarchy")?;
        app.wait_for("id:stripe.open.source.include_hierarchy")?;
        app.press_key("down")?;
        app.press_key("up")?;
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:stripe.search", timeout)?;
        app.wait_for("id:stripe.tool.source.include_hierarchy")?;
        assert!(
            app.screen()
                .layout("id:stripe.tool.source.hierarchy")?
                .is_none()
        );

        // Once Include Hierarchy is resident, filtering "hierarchy" exposes only Hierarchy.
        app.press("id:stripe.more")?;
        app.type_text("id:stripe.search", "hierarchy")?;
        app.wait_for("id:stripe.open.source.hierarchy")?;
        assert!(
            app.screen()
                .layout("id:stripe.open.source.include_hierarchy")?
                .is_none()
        );
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:stripe.search", timeout)?;
        app.wait_for("id:stripe.tool.source.hierarchy")?;

        // Moving selection down multiple rows and then narrowing to one result clamps to index 0.
        app.press("id:stripe.more")?;
        app.wait_for("id:stripe.open.tabs.bookmarks")?;
        for _ in 0..3 {
            app.press_key("down")?;
        }
        app.type_text("id:stripe.search", "find_window.title")?;
        app.wait_for("id:stripe.open.find_window.title")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:stripe.search", timeout)?;
        app.wait_for("id:stripe.tool.find_window.title")
    }

    #[test]
    fn more_tools_shows_all_resident_empty_state_when_no_unmounted_tools_remain()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<AllResidentHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("all resident workspace");
        app.wait_for("id:stripe.more")?;

        app.press("id:stripe.more")?;
        app.wait_for("所有工具窗口均已位于侧边栏")?;
        assert_eq!(app.screen().count("无匹配的工具窗口")?, 0);
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for("id:stripe.search")?;

        app.press("id:stripe.reset")?;
        app.wait_for("id:stripe.open.tabs.bookmarks")?;
        assert_eq!(app.screen().count("所有工具窗口均已位于侧边栏")?, 0);
        escape_more_tools_returns_focus(&mut app)
    }

    #[test]
    fn more_tools_matches_compact_dev_eco_density_and_type_to_filter_across_themes_and_locales()
    -> Result<(), String> {
        #[component]
        fn RuProjectHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::Ru);
            workspace_shell()
        }

        let timeout = Duration::from_secs(1);
        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<RuProjectHarness>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1160.), px(740.));
            let mut app = Headless::start(config).expect("ru compact more tools");

            app.wait_for("id:stripe.more")?;
            tab_to_more_tools(&mut app)?;
            app.press_key("enter")?;
            app.wait_for("id:stripe.chooser")?;
            app.wait_for("id:stripe.open.tabs.bookmarks")?;
            app.wait_for("id:stripe.open.tabs.resource")?;
            app.wait_for("id:stripe.reset")?;

            // Compact DevEco 26.0 layout: ~300pt width, ~22pt rows, no top header/group chrome,
            // hidden zero-space search trigger, and first row highlighted at top.
            let chooser_bounds = app.screen().layout("id:stripe.chooser")?.unwrap().bounds;
            assert_eq!(chooser_bounds.size.width, px(300.));
            let first_row = app
                .screen()
                .layout("id:stripe.row.tabs.bookmarks")?
                .unwrap();
            assert!(!first_row.clipped);
            assert_eq!(first_row.bounds.size.height, px(22.));
            assert!(first_row.bounds.origin.y - chooser_bounds.origin.y <= px(6.));
            let search_idle = app.screen().layout("id:stripe.search")?.unwrap().bounds;
            assert!(search_idle.size.height <= px(2.));
            let reset_bounds = app.screen().layout("id:stripe.reset")?.unwrap().bounds;
            assert_eq!(reset_bounds.size.height, px(22.));
            assert!(!app.screen().shows("Другие окна инструментов"));
            assert!(!app.screen().shows("Левая панель"));
            assert!(!app.screen().shows("Нижняя панель"));
            assert!(!app.screen().shows("Правая панель"));

            let first_bg = app
                .screen()
                .view_style("id:stripe.row.tabs.bookmarks")?
                .unwrap()
                .background_color;
            let second_bg = app
                .screen()
                .view_style("id:stripe.row.tabs.resource")?
                .unwrap()
                .background_color;
            assert_ne!(first_bg, second_bg);

            // Shortcut and pin badge remain separated and unclipped even in Russian.
            let shortcut_layout = app
                .screen()
                .layout("id:stripe.shortcut.tabs.bookmarks")?
                .unwrap();
            let pin_layout = app
                .screen()
                .layout("id:stripe.pin.tabs.bookmarks")?
                .unwrap();
            assert!(!shortcut_layout.clipped);
            assert!(!pin_layout.clipped);
            assert!(shortcut_layout.bounds.right() <= pin_layout.bounds.left());

            // Pressing Enter immediately activates the default-highlighted first item.
            app.press_key("enter")?;
            app.wait_for_gone("id:stripe.search", timeout)?;
            app.wait_for("id:bookmarks.panel")?;
            app.right_click("id:stripe.tool.tabs.bookmarks >> Закладки")?;
            app.wait_for("Убрать с боковой панели")?;
            app.press("Убрать с боковой панели")?;
            app.wait_for_gone("id:stripe.tool.tabs.bookmarks", timeout)?;

            // Reopen and type characters directly (without clicking search): type-to-filter opens
            // the filter field, filters out resident tools, keeps long Russian rows unclipped,
            // restores defaults on clearing, and Escape returns focus to More Tools.
            tab_to_more_tools(&mut app)?;
            app.press_key("enter")?;
            app.wait_for("id:stripe.chooser")?;
            for ch in ["i", "n", "c", "l", "u", "d", "e"] {
                app.press_key(ch)?;
            }
            app.wait_for("id:stripe.open.source.include_hierarchy")?;
            app.wait_for_gone("id:stripe.open.tabs.bookmarks", timeout)?;
            let search_active = app.screen().layout("id:stripe.search")?.unwrap().bounds;
            assert!(search_active.size.height >= px(20.));
            let long_row = app
                .screen()
                .layout("id:stripe.open.source.include_hierarchy")?
                .unwrap();
            let long_pin = app
                .screen()
                .layout("id:stripe.pin.source.include_hierarchy")?
                .unwrap();
            assert!(!long_row.clipped);
            assert!(!long_pin.clipped);
            assert!(long_row.bounds.right() <= long_pin.bounds.left());
            assert!(
                app.screen()
                    .layout("id:stripe.open.tabs.project")?
                    .is_none()
            );
            for _ in 0..7 {
                app.press_key("backspace")?;
            }
            app.wait_for("id:stripe.open.tabs.bookmarks")?;
            let search_cleared = app.screen().layout("id:stripe.search")?.unwrap().bounds;
            assert!(search_cleared.size.height <= px(2.));
            escape_more_tools_returns_focus(&mut app)?;

            // Scaled interface layout keeps shortcut & pin controls unclipped; Reset restores defaults.
            app.set_environment("zoom in", |env| env.ui_scale = 1.35)?;
            app.press("id:stripe.more")?;
            app.wait_for("id:stripe.pin.tabs.bookmarks")?;
            let scaled_shortcut = app
                .screen()
                .layout("id:stripe.shortcut.tabs.bookmarks")?
                .unwrap();
            let scaled_pin = app
                .screen()
                .layout("id:stripe.pin.tabs.bookmarks")?
                .unwrap();
            assert!(!scaled_shortcut.clipped);
            assert!(!scaled_pin.clipped);
            assert!(scaled_shortcut.bounds.right() <= scaled_pin.bounds.left());
            app.press("id:stripe.pin.tabs.resource")?;
            app.wait_for("id:stripe.tool.tabs.resource")?;
            app.press("id:stripe.reset")?;
            app.wait_for_gone("id:stripe.tool.tabs.resource", timeout)?;
            escape_more_tools_returns_focus(&mut app)?;
        }
        Ok(())
    }

    #[component]
    fn FindShortcutHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::update_active_content("seed".into());
        crate::panels::search::reset_workspace();
        crate::workbench::apply_keymap(open_deveco_core::KeymapSettings::default());
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || match store::dock::active_tool() {
                    Some(tool) => format!("Active tool {}", tool.key()),
                    None => "Active tool none".to_owned(),
                })
                .test_id("find-active-tool"),
            )
            .child(
                text(|| format!("Content={}", store::active_content()))
                    .test_id("find-editor-content"),
            )
            .child(text(|| {
                format!(
                    "Tabs {:?} Active {:?}",
                    store::open_tabs(),
                    store::active_file_index(),
                )
            }))
            .child(crate::controls::secondary_button(
                "Override Search Key",
                || {
                    let mut prefs = open_deveco_core::KeymapSettings::default();
                    prefs
                        .overrides
                        .entry(prefs.preset)
                        .or_default()
                        .insert("tabs.search".into(), "ctrl+alt+9".into());
                    crate::workbench::apply_keymap(prefs);
                },
            ))
            .child(crate::controls::secondary_button(
                "Clear Search Key",
                || {
                    let mut prefs = open_deveco_core::KeymapSettings::default();
                    prefs
                        .overrides
                        .entry(prefs.preset)
                        .or_default()
                        .insert("tabs.search".into(), String::new());
                    crate::workbench::apply_keymap(prefs);
                },
            ))
            .child(crate::controls::secondary_button("Reset Keymap", || {
                crate::workbench::apply_keymap(open_deveco_core::KeymapSettings::default());
            }))
            .child(workspace_shell())
            .child(crate::plugins::plugin_window())
    }

    #[test]
    fn find_shortcut_opens_focuses_preserves_query_syncs_more_tools_and_blocks_modals()
    -> Result<(), String> {
        let timeout = Duration::from_secs(1);
        let mut light_row_bg = None;
        let mut dark_row_bg = None;

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<FindShortcutHarness>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1160.), px(740.));
            let mut app = Headless::start(config).expect("find shortcut workspace");

            // 1. More Tool Windows exposes Search with Cmd+3 badge across Light/Dark themes.
            app.wait_for("id:stripe.more")?;
            app.press("id:stripe.more")?;
            app.wait_for("id:stripe.open.tabs.search")?;
            let shortcut_bounds = app
                .screen()
                .layout("id:stripe.shortcut.tabs.search")?
                .unwrap();
            let pin_bounds = app.screen().layout("id:stripe.pin.tabs.search")?.unwrap();
            assert!(!shortcut_bounds.clipped);
            assert!(shortcut_bounds.bounds.right() <= pin_bounds.bounds.left());
            assert!(
                app.screen()
                    .matches("id:stripe.shortcut.tabs.search >> text:⌘3")?
            );
            let row_id = "id:stripe.row.tabs.search";
            let idle_bg = app.screen().view_style(row_id)?.unwrap().background_color;
            app.hover(row_id)?;
            let hover_bg = app.screen().view_style(row_id)?.unwrap().background_color;
            assert_ne!(idle_bg, hover_bg);
            assert!(hover_bg.is_some());
            if scheme == nsh_core::platform::ColorScheme::Light {
                light_row_bg = hover_bg;
            } else {
                dark_row_bg = hover_bg;
            }
            app.press_key("escape")?;
            app.wait_for_gone("id:stripe.search", timeout)?;

            // 2. Active modal input must block global Find shortcut from leaking behind modal.
            app.press_key("mod+shift+p")?;
            app.wait_for("id:workbench.query")?;
            app.press_key("mod+3")?;
            assert!(app.screen().layout("id:search.query")?.is_none());
            app.press_key("escape")?;
            app.wait_for_gone("id:workbench.query", timeout)?;

            // 3. Pressing Mod+3 opens Find, focuses its input, and accepts typed text directly.
            app.press_key("mod+3")?;
            app.wait_for("id:search.panel")?;
            app.wait_for("id:search.query")?;
            app.wait_for("Active tool tabs.search")?;
            for ch in ["a", "r", "k"] {
                app.press_key(ch)?;
            }
            app.wait_until("search input typed via focus", timeout, |screen| {
                screen.input_text("id:search.query").ok().flatten() == Some("ark")
            })?;

            // 4. Escape returns focus to editor without clearing Find query or closing results.
            app.press_key("escape")?;
            app.press_key("x")?;
            app.wait_for("Content=xseed")?;
            assert_eq!(app.screen().input_text("id:search.query")?, Some("ark"));

            // 5. Pressing Mod+3 from editor refocuses Find instead of hiding it, keeping query intact.
            app.press_key("mod+3")?;
            app.wait_for("id:search.query")?;
            app.press_key("t")?;
            app.wait_until(
                "search input refocused with query preserved",
                timeout,
                |screen| screen.input_text("id:search.query").ok().flatten() == Some("arkt"),
            )?;
            app.wait_for("Content=xseed")?;

            // 6. Pressing Mod+3 while Find is already focused toggles it closed and reopens with query preserved.
            app.press_key("mod+3")?;
            app.wait_for_gone("id:search.query", timeout)?;
            app.press_key("y")?;
            app.wait_for("Content=xyseed")?;
            app.press_key("mod+3")?;
            app.wait_for("id:search.query")?;
            assert_eq!(app.screen().input_text("id:search.query")?, Some("arkt"));

            // 7. Keymap override updates More Tool Windows hint dynamically, moves shortcut dispatch, and keeps Alt+3 intact.
            app.press("Override Search Key")?;
            app.press_key("ctrl+alt+9")?;
            app.wait_for_gone("id:search.query", timeout)?;
            app.press_key("mod+3")?;
            assert!(app.screen().layout("id:search.query")?.is_none());
            app.right_click("id:stripe.tool.tabs.search >> Search")?;
            app.wait_for("Remove from Sidebar")?;
            app.press("Remove from Sidebar")?;
            app.wait_for_gone("id:stripe.tool.tabs.search", timeout)?;
            app.press("id:stripe.more")?;
            app.wait_for("id:stripe.shortcut.tabs.search >> text:⌃⌥9")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:stripe.search", timeout)?;

            app.press("Clear Search Key")?;
            app.press("id:stripe.more")?;
            app.wait_for("id:stripe.open.tabs.search")?;
            assert!(
                app.screen()
                    .layout("id:stripe.shortcut.tabs.search")?
                    .is_none()
            );
            app.press_key("escape")?;
            app.wait_for_gone("id:stripe.search", timeout)?;

            app.press("Reset Keymap")?;
            app.press_key("alt+3")?;
            app.wait_for("id:programming-agent-panel")?;
        }

        assert_ne!(light_row_bg, dark_row_bg);

        for os in [Os::Windows, Os::Linux] {
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<FindShortcutHarness>());
            config.environment.os = os;
            config.viewport = Size::new(px(1160.), px(740.));
            let mut app = Headless::start(config).expect("non-macos find shortcut");
            app.wait_for("id:stripe.more")?;
            app.press("id:stripe.more")?;
            app.wait_for("id:stripe.shortcut.tabs.search >> text:Ctrl+3")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:stripe.search", timeout)?;
            app.press_key("mod+3")?;
            app.wait_for("id:search.query")?;
        }
        Ok(())
    }

    #[component]
    fn OhpmMoreToolsHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(crate::controls::secondary_button("Lang En", || {
                        store::set_ui_language(LanguageOption::En);
                    }))
                    .child(crate::controls::secondary_button("Lang ZhCn", || {
                        store::set_ui_language(LanguageOption::ZhCn);
                    }))
                    .child(crate::controls::secondary_button("Lang ZhTw", || {
                        store::set_ui_language(LanguageOption::ZhTw);
                    }))
                    .child(crate::controls::secondary_button("Lang Ru", || {
                        store::set_ui_language(LanguageOption::Ru);
                    }))
                    .child(text(|| format!("ohpm_vis:{}", Tool::Ohpm.visible())))
                    .child(text(|| {
                        format!(
                            "ohpm_idx_vis:{}",
                            Tool::Left(LeftToolTab::OhpmIndex).visible()
                        )
                    })),
            )
            .child(workspace_shell())
    }

    #[test]
    fn more_tools_locates_ohpm_index_across_languages_and_themes_without_duplicates()
    -> Result<(), String> {
        let timeout = Duration::from_secs(2);
        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<OhpmMoreToolsHarness>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1160.), px(740.));
            let mut app = Headless::start(config).expect("ohpm more tools harness");
            app.wait_for("id:stripe.more")?;

            // 1. Default workspace has Tool::Ohpm in More Tool Windows across all 4 UI locales,
            // matching both the active localized full name and English "OHPM Index".
            for (button, expected_label, queries) in [
                (
                    "Lang En",
                    "OHPM Index",
                    ["OHPM Index", "ohpm index", "OHPM"],
                ),
                (
                    "Lang ZhCn",
                    "OHPM 索引",
                    ["OHPM 索引", "OHPM Index", "ohpm index"],
                ),
                (
                    "Lang ZhTw",
                    "OHPM 索引",
                    ["OHPM 索引", "OHPM Index", "ohpm index"],
                ),
                (
                    "Lang Ru",
                    "Индекс OHPM",
                    ["Индекс OHPM", "OHPM Index", "ohpm index"],
                ),
            ] {
                app.press(button)?;
                app.wait_for(&format!(
                    "id:stripe.tool.tabs.ohpm_index >> {expected_label}"
                ))?;
                for query in queries {
                    app.press("id:stripe.more")?;
                    app.wait_for("id:stripe.search")?;
                    app.type_text("id:stripe.search", query)?;
                    app.wait_for(&format!("id:stripe.open.tabs.ohpm >> {expected_label}"))?;
                    escape_more_tools_returns_focus(&mut app)?;
                    app.wait_for("ohpm_vis:false")?;
                    assert_eq!(app.screen().count("id:ohpm.tool-header")?, 0);
                }
            }

            // 2. Keyboard Enter opens OHPM Index once without creating duplicate tools or windows,
            // and pinning/language switching preserves a single rail icon.
            app.press("Lang En")?;
            app.wait_for("id:stripe.tool.tabs.ohpm_index >> OHPM Index")?;
            app.press("id:stripe.more")?;
            app.type_text("id:stripe.search", "OHPM Index")?;
            app.wait_for("id:stripe.open.tabs.ohpm >> OHPM Index")?;
            app.press_key("enter")?;
            app.wait_for_gone("id:stripe.search", timeout)?;
            app.wait_for("id:ohpm.tool-header")?;
            app.wait_for("ohpm_vis:true")?;
            assert_eq!(app.screen().count("id:ohpm.tool-header")?, 1);
            assert_eq!(app.screen().count("id:stripe.tool.tabs.ohpm")?, 1);
            assert_eq!(app.window_ids()?, ["main"]);

            app.press("Lang ZhCn")?;
            app.wait_for("id:stripe.tool.tabs.ohpm >> OHPM 索引")?;
            assert_eq!(app.screen().count("id:ohpm.tool-header")?, 1);
            assert_eq!(app.screen().count("id:stripe.tool.tabs.ohpm")?, 1);

            // 3. Removing LeftToolTab::OhpmIndex places tabs.ohpm_index into More Tool Windows,
            // where it matches both localized and English full names across languages without "Ohpm Index".
            app.press("Lang En")?;
            app.wait_for("id:stripe.tool.tabs.ohpm_index >> OHPM Index")?;
            app.right_click("id:stripe.tool.tabs.ohpm_index >> OHPM Index")?;
            app.wait_for("Remove from Sidebar")?;
            app.press("Remove from Sidebar")?;
            app.wait_for_gone("id:stripe.tool.tabs.ohpm_index", timeout)?;

            for (button, expected_label, queries) in [
                ("Lang Ru", "Индекс OHPM", ["Индекс OHPM", "OHPM Index"]),
                ("Lang ZhCn", "OHPM 索引", ["OHPM 索引", "OHPM Index"]),
                ("Lang ZhTw", "OHPM 索引", ["OHPM 索引", "OHPM Index"]),
                ("Lang En", "OHPM Index", ["ohpm index", "OHPM Index"]),
            ] {
                app.press(button)?;
                for query in queries {
                    app.press("id:stripe.more")?;
                    app.wait_for("id:stripe.search")?;
                    app.type_text("id:stripe.search", query)?;
                    app.wait_for(&format!(
                        "id:stripe.open.tabs.ohpm_index >> {expected_label}"
                    ))?;
                    assert!(!app.screen().shows("Ohpm Index"));
                    escape_more_tools_returns_focus(&mut app)?;
                }
            }

            app.press("id:stripe.more")?;
            app.type_text("id:stripe.search", "OHPM Index")?;
            app.wait_for("id:stripe.open.tabs.ohpm_index >> OHPM Index")?;
            app.press_key("enter")?;
            app.wait_for_gone("id:stripe.search", timeout)?;
            app.wait_for("id:stripe.tool.tabs.ohpm_index")?;
            app.wait_for("ohpm_idx_vis:true")?;
            assert_eq!(app.screen().count("id:stripe.tool.tabs.ohpm_index")?, 1);

            // Cleanly close opened Tool::Ohpm between Light and Dark passes.
            app.right_click("id:stripe.tool.tabs.ohpm >> OHPM Index")?;
            app.wait_for("Remove from Sidebar")?;
            app.press("Remove from Sidebar")?;
            app.wait_for_gone("id:stripe.tool.tabs.ohpm", timeout)?;
        }
        Ok(())
    }

    #[test]
    fn more_tools_locates_quick_start_across_languages_and_themes_without_duplicates()
    -> Result<(), String> {
        let timeout = Duration::from_secs(2);
        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<OhpmMoreToolsHarness>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1160.), px(740.));
            let mut app = Headless::start(config).expect("quick start more tools harness");
            app.wait_for("id:stripe.more")?;

            for (button, expected_label, queries) in [
                (
                    "Lang En",
                    "Quick Start",
                    ["Quick Start", "quick start", "quickstart"],
                ),
                (
                    "Lang ZhCn",
                    "快速入门",
                    ["快速入门", "Quick Start", "quick start"],
                ),
                (
                    "Lang ZhTw",
                    "快速入門",
                    ["快速入門", "Quick Start", "quick start"],
                ),
                (
                    "Lang Ru",
                    "Быстрый старт",
                    ["Быстрый старт", "Quick Start", "quick start"],
                ),
            ] {
                app.press(button)?;
                app.wait_for(&format!(
                    "id:stripe.tool.tabs.ohpm_index >> {}",
                    match button {
                        "Lang ZhCn" | "Lang ZhTw" => "OHPM 索引",
                        "Lang Ru" => "Индекс OHPM",
                        _ => "OHPM Index",
                    }
                ))?;
                for query in queries {
                    app.press("id:stripe.more")?;
                    app.wait_for("id:stripe.search")?;
                    app.type_text("id:stripe.search", query)?;
                    app.wait_for(&format!("id:stripe.open.learn.start >> {expected_label}"))?;
                    escape_more_tools_returns_focus(&mut app)?;
                    assert_eq!(app.screen().count("id:quick-start")?, 0);
                }
            }

            // Pinning moves Quick Start to right stripe without duplicates, unpinning/removing restores search.
            app.press("Lang En")?;
            app.wait_for("id:stripe.tool.tabs.ohpm_index >> OHPM Index")?;
            app.press("id:stripe.more")?;
            app.type_text("id:stripe.search", "Quick Start")?;
            app.wait_for("id:stripe.open.learn.start >> Quick Start")?;
            app.press("id:stripe.pin.learn.start")?;
            app.wait_for_gone("id:stripe.open.learn.start", timeout)?;
            escape_more_tools_returns_focus(&mut app)?;
            app.wait_for("id:stripe.tool.learn.start")?;
            assert_eq!(app.screen().count("id:stripe.tool.learn.start")?, 1);

            app.right_click("id:stripe.tool.learn.start >> Quick Start")?;
            app.wait_for("Remove from Sidebar")?;
            app.press("Remove from Sidebar")?;
            app.wait_for_gone("id:stripe.tool.learn.start", timeout)?;

            // Keyboard Enter opens Quick Start once, and Escape dismisses it cleanly.
            app.press("id:stripe.more")?;
            app.type_text("id:stripe.search", "Quick Start")?;
            app.wait_for("id:stripe.open.learn.start >> Quick Start")?;
            app.press_key("enter")?;
            app.wait_for_gone("id:stripe.search", timeout)?;
            app.wait_for("id:dock.RightTop >> id:quick-start")?;
            assert_eq!(app.screen().count("id:quick-start")?, 1);
            assert_eq!(app.screen().count("id:stripe.tool.learn.start")?, 1);
            app.press_key("escape")?;
            app.wait_for_gone("id:quick-start", timeout)?;

            // Clean up stripe pin/recent state before next theme pass.
            app.right_click("id:stripe.tool.learn.start >> Quick Start")?;
            app.wait_for("Remove from Sidebar")?;
            app.press("Remove from Sidebar")?;
            app.wait_for_gone("id:stripe.tool.learn.start", timeout)?;
        }
        Ok(())
    }

    #[component]
    fn PartnerSdkStripeHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let mut catalog = open_deveco_core::kit::KitCatalog::default();
        catalog.groups.push(open_deveco_core::kit::KitGroup {
            name: "LocationKit".into(),
            snippets: vec![open_deveco_core::kit::KitSnippet {
                kit: "LocationKit".into(),
                name: "Nearby".into(),
                code: "let nearby = 1;".into(),
                permissions: vec!["ohos.permission.LOCATION".into()],
                ..Default::default()
            }],
            ..Default::default()
        });
        catalog.partners.push(open_deveco_core::kit::PartnerSdk {
            name: "Sample Maps SDK".into(),
            package: "@example/maps".into(),
            publisher: "Example".into(),
            version: "1.2.0".into(),
            category: "Maps".into(),
            description: "Map rendering partner SDK".into(),
            guide: "Maps setup guide".into(),
            permissions: vec!["Maps permission".into()],
            compatibility: String::new(),
            api: String::new(),
            registry: None,
        });
        store::kit::seed_catalog(catalog);
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(crate::controls::secondary_button("Lang En", || {
                        store::set_ui_language(LanguageOption::En);
                    }))
                    .child(crate::controls::secondary_button("Lang ZhCn", || {
                        store::set_ui_language(LanguageOption::ZhCn);
                    }))
                    .child(crate::controls::secondary_button("Lang ZhTw", || {
                        store::set_ui_language(LanguageOption::ZhTw);
                    }))
                    .child(crate::controls::secondary_button("Lang Ru", || {
                        store::set_ui_language(LanguageOption::Ru);
                    }))
                    .child(text(|| {
                        format!(
                            "MigVis {} ApiVis {}",
                            store::migration::migrate_visible(),
                            store::migration::visible()
                        )
                    })),
            )
            .child(workspace_shell())
            .child(crate::panels::kit::partners_window())
    }

    #[test]
    fn more_tools_locates_partner_sdk_across_languages_and_opens_independently()
    -> Result<(), String> {
        let timeout = Duration::from_secs(2);
        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<PartnerSdkStripeHarness>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1160.), px(740.));
            let mut app = Headless::start(config).expect("partner sdk more tools harness");
            app.wait_for("id:stripe.more")?;

            // 1. Searchable across all 4 locales even while Kit Assistant is resident on right stripe.
            for (button, partner_label, partner_queries) in [
                (
                    "Lang En",
                    "Partner SDK",
                    ["Partner SDK", "partner sdk", "kit.partner"],
                ),
                (
                    "Lang ZhCn",
                    "合作伙伴 SDK",
                    ["合作伙伴 SDK", "Partner SDK", "kit.partner"],
                ),
                (
                    "Lang ZhTw",
                    "合作夥伴 SDK",
                    ["合作夥伴 SDK", "Partner SDK", "kit.partner"],
                ),
                (
                    "Lang Ru",
                    "Партнёрские SDK",
                    ["Партнёрские SDK", "Partner SDK", "kit.partner"],
                ),
            ] {
                app.press(button)?;
                app.wait_for(&format!(
                    "id:stripe.tool.tabs.ohpm_index >> {}",
                    match button {
                        "Lang ZhCn" | "Lang ZhTw" => "OHPM 索引",
                        "Lang Ru" => "Индекс OHPM",
                        _ => "OHPM Index",
                    }
                ))?;
                for query in partner_queries {
                    app.press("id:stripe.more")?;
                    app.wait_for("id:stripe.search")?;
                    app.type_text("id:stripe.search", query)?;
                    app.wait_for(&format!("id:stripe.open.kit.partner >> {partner_label}"))?;
                    assert_eq!(app.screen().count("id:stripe.open.kit.title")?, 0);
                    escape_more_tools_returns_focus(&mut app)?;
                    assert_eq!(app.screen().count("id:partner-body")?, 0);
                }
            }

            // Remove Kit Assistant from right stripe and verify both remain distinct in search across locales.
            app.press("Lang En")?;
            app.wait_for("id:stripe.tool.kit.title >> Kit Assistant")?;
            app.right_click("id:stripe.tool.kit.title >> Kit Assistant")?;
            app.wait_for("Remove from Sidebar")?;
            app.press("Remove from Sidebar")?;
            app.wait_for_gone("id:stripe.tool.kit.title", timeout)?;

            for (button, partner_label, partner_query, kit_label, kit_query) in [
                (
                    "Lang En",
                    "Partner SDK",
                    "Partner SDK",
                    "Kit Assistant",
                    "Kit Assistant",
                ),
                (
                    "Lang ZhCn",
                    "合作伙伴 SDK",
                    "合作伙伴 SDK",
                    "Kit 助手",
                    "Kit 助手",
                ),
                (
                    "Lang ZhTw",
                    "合作夥伴 SDK",
                    "合作夥伴 SDK",
                    "Kit 助理",
                    "Kit 助理",
                ),
                (
                    "Lang Ru",
                    "Партнёрские SDK",
                    "Партнёрские SDK",
                    "Помощник Kit",
                    "Помощник Kit",
                ),
            ] {
                app.press(button)?;
                app.wait_for(&format!(
                    "id:stripe.tool.tabs.ohpm_index >> {}",
                    match button {
                        "Lang ZhCn" | "Lang ZhTw" => "OHPM 索引",
                        "Lang Ru" => "Индекс OHPM",
                        _ => "OHPM Index",
                    }
                ))?;
                app.press("id:stripe.more")?;
                app.type_text("id:stripe.search", partner_query)?;
                app.wait_for(&format!("id:stripe.open.kit.partner >> {partner_label}"))?;
                assert_eq!(app.screen().count("id:stripe.open.kit.title")?, 0);
                escape_more_tools_returns_focus(&mut app)?;

                app.press("id:stripe.more")?;
                app.type_text("id:stripe.search", kit_query)?;
                app.wait_for(&format!("id:stripe.open.kit.title >> {kit_label}"))?;
                assert_eq!(app.screen().count("id:stripe.open.kit.partner")?, 0);
                escape_more_tools_returns_focus(&mut app)?;
            }

            // 2. Pinning places Partner SDK on the right stripe without duplicates; remove clears it.
            app.press("Lang En")?;
            app.wait_for("id:stripe.tool.tabs.ohpm_index >> OHPM Index")?;
            app.press("id:stripe.more")?;
            app.type_text("id:stripe.search", "Partner SDK")?;
            app.wait_for("id:stripe.open.kit.partner >> Partner SDK")?;
            app.press("id:stripe.pin.kit.partner")?;
            app.wait_for_gone("id:stripe.open.kit.partner", timeout)?;
            escape_more_tools_returns_focus(&mut app)?;

            app.wait_for("id:stripe.tool.kit.partner")?;
            assert_eq!(app.screen().count("id:stripe.tool.kit.partner")?, 1);
            let right = app
                .screen()
                .layout("id:stripe.right")?
                .ok_or_else(|| "missing right stripe".to_owned())?
                .bounds;
            let pinned_icon = app
                .screen()
                .layout("id:stripe.tool.kit.partner")?
                .ok_or_else(|| "missing right stripe partner sdk icon".to_owned())?;
            assert!(pinned_icon.bounds.origin.x >= right.origin.x);
            assert!(!pinned_icon.clipped);

            app.right_click("id:stripe.tool.kit.partner >> Partner SDK")?;
            app.wait_for("Remove from Sidebar")?;
            app.press("Remove from Sidebar")?;
            app.wait_for_gone("id:stripe.tool.kit.partner", timeout)?;

            // 3. With Kit Assistant open and filtered, activating Partner SDK via Enter opens
            // directly to the Partner SDK view without disturbing Kit Assistant, and Escape closes.
            app.press("id:stripe.more")?;
            app.type_text("id:stripe.search", "Kit Assistant")?;
            app.wait_for("id:stripe.open.kit.title >> Kit Assistant")?;
            app.press_key("enter")?;
            app.wait_for("id:kit-search")?;
            app.type_text("id:kit-search", "Nearby")?;
            assert_eq!(app.screen().input_text("id:kit-search")?, Some("Nearby"));

            app.press("id:stripe.more")?;
            app.type_text("id:stripe.search", "Partner SDK")?;
            app.wait_for("id:stripe.open.kit.partner >> Partner SDK")?;
            app.press_key("enter")?;
            app.wait_for_gone("id:stripe.search", timeout)?;
            app.wait_for("id:partner-body")?;
            app.wait_for("Sample Maps SDK")?;
            assert_eq!(app.screen().count("id:partner-body")?, 1);
            assert_eq!(app.screen().count("id:stripe.tool.kit.partner")?, 1);
            assert_eq!(app.screen().input_text("id:kit-search")?, Some("Nearby"));

            app.press_key("escape")?;
            app.wait_for_gone("id:partner-body", timeout)?;
            assert_eq!(app.screen().input_text("id:kit-search")?, Some("Nearby"));

            // 4. Pin and toggle directly from the right stripe button.
            app.press("id:stripe.more")?;
            app.type_text("id:stripe.search", "Partner SDK")?;
            app.wait_for("id:stripe.pin.kit.partner")?;
            app.press("id:stripe.pin.kit.partner")?;
            app.wait_for_gone("id:stripe.open.kit.partner", timeout)?;
            escape_more_tools_returns_focus(&mut app)?;
            app.wait_for("id:stripe.tool.kit.partner >> Partner SDK")?;
            app.press("id:stripe.tool.kit.partner >> Partner SDK")?;
            app.wait_for("id:partner-body")?;
            app.press("id:stripe.tool.kit.partner >> Partner SDK")?;
            app.wait_for_gone("id:partner-body", timeout)?;

            // Clean up stripe pin/Kit Assistant state before next theme pass.
            app.right_click("id:stripe.tool.kit.partner >> Partner SDK")?;
            app.wait_for("Remove from Sidebar")?;
            app.press("Remove from Sidebar")?;
            app.wait_for_gone("id:stripe.tool.kit.partner", timeout)?;
            app.press("id:stripe.more")?;
            app.press("id:stripe.reset")?;
            escape_more_tools_returns_focus(&mut app)?;
        }
        Ok(())
    }

    #[component]
    fn MigrateAssistantStripeHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(crate::controls::secondary_button("Lang En", || {
                        store::set_ui_language(LanguageOption::En);
                    }))
                    .child(crate::controls::secondary_button("Lang ZhCn", || {
                        store::set_ui_language(LanguageOption::ZhCn);
                    }))
                    .child(crate::controls::secondary_button("Lang ZhTw", || {
                        store::set_ui_language(LanguageOption::ZhTw);
                    }))
                    .child(crate::controls::secondary_button("Lang Ru", || {
                        store::set_ui_language(LanguageOption::Ru);
                    }))
                    .child(text(|| {
                        format!(
                            "MigVis {} ApiVis {}",
                            store::migration::migrate_visible(),
                            store::migration::visible()
                        )
                    })),
            )
            .child(workspace_shell())
    }

    #[test]
    fn more_tools_separates_migrate_assistant_from_api_change_across_locales() -> Result<(), String>
    {
        let timeout = Duration::from_secs(2);
        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<MigrateAssistantStripeHarness>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1160.), px(740.));
            let mut app = Headless::start(config).expect("migrate assistant stripe harness");
            app.wait_for("id:stripe.more")?;

            // 1. Migrate Assistant and API Change Assistant appear separately across all 4 locales.
            for (button, migrate_label, api_label, queries) in [
                (
                    "Lang En",
                    "Migrate Assistant",
                    "API Change Assistant",
                    ["Migrate Assistant", "OHPM"],
                ),
                (
                    "Lang ZhCn",
                    "迁移助手",
                    "API 变更助手",
                    ["迁移助手", "Migrate Assistant"],
                ),
                (
                    "Lang ZhTw",
                    "遷移助手",
                    "API 變更助手",
                    ["遷移助手", "Migrate Assistant"],
                ),
                (
                    "Lang Ru",
                    "Помощник миграции",
                    "Помощник по изменениям API",
                    ["Помощник миграции", "Migrate Assistant"],
                ),
            ] {
                app.press(button)?;
                app.wait_for(&format!(
                    "id:stripe.tool.tabs.terminal >> {}",
                    match button {
                        "Lang ZhCn" => "终端",
                        "Lang ZhTw" => "終端機",
                        "Lang Ru" => "Терминал",
                        _ => "Terminal",
                    }
                ))?;
                for query in queries {
                    app.press("id:stripe.more")?;
                    app.wait_for("id:stripe.search")?;
                    app.type_text("id:stripe.search", query)?;
                    app.wait_for(&format!(
                        "id:stripe.open.migration.migrate_title >> {migrate_label}"
                    ))?;
                    assert_eq!(app.screen().count("id:stripe.open.migration.title")?, 0);
                    escape_more_tools_returns_focus(&mut app)?;
                }
                app.press("id:stripe.more")?;
                app.wait_for("id:stripe.search")?;
                app.type_text("id:stripe.search", api_label)?;
                app.wait_for(&format!("id:stripe.open.migration.title >> {api_label}"))?;
                assert_eq!(
                    app.screen()
                        .count("id:stripe.open.migration.migrate_title")?,
                    0
                );
                escape_more_tools_returns_focus(&mut app)?;
            }

            // 2. Activating Migrate Assistant via keyboard opens it independently without activating API Change Assistant,
            // and Escape closes it cleanly while preserving editor state.
            app.press("Lang En")?;
            app.wait_for("id:stripe.tool.tabs.terminal >> Terminal")?;
            app.press("id:stripe.more")?;
            app.type_text("id:stripe.search", "Migrate Assistant")?;
            app.wait_for("id:stripe.open.migration.migrate_title >> Migrate Assistant")?;
            app.press_key("enter")?;
            app.wait_for_gone("id:stripe.search", timeout)?;
            app.wait_for("id:migration.migrate.panel")?;
            app.wait_for("id:migration.ops.overview")?;
            app.wait_for("MigVis true ApiVis false")?;
            assert_eq!(app.screen().count("id:migration.panel")?, 0);
            assert_eq!(
                app.screen()
                    .count("id:stripe.tool.migration.migrate_title")?,
                1
            );
            assert_eq!(app.screen().count("id:stripe.tool.migration.title")?, 0);

            app.press_key("escape")?;
            app.wait_for_gone("id:migration.migrate.panel", timeout)?;
            app.wait_for("MigVis false ApiVis false")?;

            // 3. Reopen via bottom stripe toggle, remove via context menu, then verify API Change Assistant opens cleanly.
            app.press("id:stripe.tool.migration.migrate_title >> Migrate Assistant")?;
            app.wait_for("id:migration.migrate.panel")?;
            app.wait_for("MigVis true ApiVis false")?;

            app.right_click("id:stripe.tool.migration.migrate_title >> Migrate Assistant")?;
            app.wait_for("Remove from Sidebar")?;
            app.press("Remove from Sidebar")?;
            app.wait_for_gone("id:stripe.tool.migration.migrate_title", timeout)?;
            app.wait_for_gone("id:migration.migrate.panel", timeout)?;
            app.wait_for("MigVis false ApiVis false")?;

            app.press("id:stripe.more")?;
            app.type_text("id:stripe.search", "API Change Assistant")?;
            app.wait_for("id:stripe.open.migration.title >> API Change Assistant")?;
            app.press_key("enter")?;
            app.wait_for_gone("id:stripe.search", timeout)?;
            app.wait_for("id:migration.panel")?;
            app.wait_for("MigVis false ApiVis true")?;
        }
        Ok(())
    }

    #[test]
    fn coverage_more_entry_opens_reports_directly_without_running() -> Result<(), String> {
        #[component]
        fn CoverageEntryHarness() -> impl IntoElement {
            untracked(|| {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                crate::plugins::initialize();
            });
            view()
                .size_full()
                .flex_col()
                .child(text(|| {
                    format!(
                        "visible={} running={}",
                        store::BottomTab::Reports.visible(),
                        store::tool_running()
                    )
                }))
                .child(text(|| format!("tab={:?}", store::active_bottom_tab())))
                .child(stripe(true, std::array::from_fn(|_| signal(false))))
                .child(store::report_panel())
        }

        let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
            nsh_testing::windowed_root::<CoverageEntryHarness>(),
        ))
        .unwrap();
        let timeout = std::time::Duration::from_secs(2);
        app.wait_for("id:stripe.more")?;

        // Open More popup and cancel with Escape -> Reports stays closed.
        app.press("id:stripe.more")?;
        app.wait_for("id:stripe.search")?;
        app.type_text("id:stripe.search", "Coverage")?;
        app.wait_for("id:stripe.open.testing.coverage")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:stripe.search", timeout)?;
        app.wait_for("text:visible=false running=false")?;

        // Open Coverage from More via keyboard Enter -> opens empty state without running.
        app.press("id:stripe.more")?;
        app.wait_for("id:stripe.search")?;
        app.type_text("id:stripe.search", "Coverage")?;
        app.wait_for("id:stripe.open.testing.coverage")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:stripe.search", timeout)?;
        app.wait_for("text:visible=true running=false")?;
        app.wait_for("text:tab=Reports")?;
        Ok(())
    }
}
