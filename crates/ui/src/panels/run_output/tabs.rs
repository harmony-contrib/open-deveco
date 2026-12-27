//! Shared Run and Debug tab strip. Actions are bound to stable session IDs,
//! including context actions on an inactive tab.
use crate::{
    controls::{
        GroupedTab, button, grouped_tabs, hint_tooltip, icon_button, icon_menu,
        icon_menu_radio_action, menu_action, primary_button, secondary_button, with_context_menu,
    },
    i18n::tr,
    icons::Lucide,
    store::BottomTab,
};
use nsh_base::theme;
use nsh_core::prelude::*;
use std::rc::Rc;

#[derive(Clone, Copy)]
pub(crate) struct Tabs {
    pub prefix: &'static str,
    pub tabs: fn() -> Vec<u64>,
    pub selected: fn() -> Option<u64>,
    pub live: fn(u64) -> bool,
    pub label: fn(u64) -> SharedString,
    pub pinned: fn(u64) -> bool,
    pub toggle_pin: fn(u64),
    pub select: fn(u64),
    pub close: fn(u64),
}

impl Tabs {
    fn item(self, id: u64) -> impl IntoElement {
        let selected = computed(move || (self.selected)() == Some(id));
        let pinned = computed(move || (self.pinned)(id));
        let title = computed(move || (self.label)(id));
        let anchor = element_ref();
        effect(move || {
            if selected.get() {
                anchor.reveal(Default::default());
            }
        });
        let pin = move || (self.toggle_pin)(id);
        let close = move || (self.close)(id);
        let pin_text = move || {
            tr(if pinned.get() {
                "run_tabs.unpin"
            } else {
                "run_tabs.pin"
            })()
        };
        let tab = view()
            .element_ref(&anchor)
            .h(move || px(crate::theme::display::dock_tab_height()))
            .px_1()
            .flex_shrink_0()
            .flex_row()
            .items_center()
            .border_b(px(2.))
            .border_color(move || {
                if selected.get() {
                    theme().ring
                } else {
                    theme().background
                }
            })
            .hover(|s| s.bg(|| theme().accent))
            .child(
                button()
                    .test_id(&format!("{}-tab-{id}", self.prefix))
                    .accessibility_label(move || title.get())
                    .tooltip(hint_tooltip(move || title.get()))
                    .selected(move || selected.get())
                    .on_press(move || (self.select)(id))
                    .flex_row()
                    .px_1()
                    .gap_1()
                    .items_center()
                    .h_full()
                    .child(when(
                        move || (self.live)(id),
                        || {
                            view()
                                .w(px(6.))
                                .h(px(6.))
                                .rounded_full()
                                .bg(crate::theme::success)
                        },
                    ))
                    .child(
                        text(move || title.get())
                            .max_w(px(164.))
                            .truncate()
                            .text_size(px(13.))
                            .text_color(move || {
                                if selected.get() {
                                    theme().foreground
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                    ),
            )
            .child(when(
                move || pinned.get(),
                move || {
                    icon_button(Lucide::Pin, pin_text, || true, pin)
                        .test_id(&format!("{}-unpin-{id}", self.prefix))
                        .w(px(20.))
                        .h(px(20.))
                },
            ))
            .child(when(
                move || !pinned.get(),
                move || {
                    icon_button(Lucide::X, tr("run_tabs.close"), || false, close)
                        .test_id(&format!("{}-close-{id}", self.prefix))
                        .w(px(20.))
                        .h(px(20.))
                },
            ));
        with_context_menu(
            tab,
            [
                menu_action(pin_text, pin).into_element(),
                menu_action(tr("run_tabs.close"), close)
                    .disabled(move || pinned.get())
                    .into_element(),
            ],
        )
    }

    fn tool(self) -> crate::store::dock::Tool {
        crate::store::dock::Tool::Bottom(if self.prefix == "debug" {
            BottomTab::Debug
        } else {
            BottomTab::Run
        })
    }

    fn grouped(self) -> impl IntoElement {
        let prefix = self.prefix;
        let tabs = self.tabs;
        let selected = self.selected;
        let label = self.label;
        let pinned = self.pinned;
        let select = self.select;
        let close = self.close;
        grouped_tabs(
            prefix,
            move || selected().map(label).unwrap_or_default(),
            move || {
                tabs()
                    .into_iter()
                    .map(|id| {
                        let is_pinned = pinned(id);
                        let dismiss: Option<Rc<dyn Fn()>> =
                            (!is_pinned).then(|| Rc::new(move || close(id)) as Rc<dyn Fn()>);
                        GroupedTab {
                            key: id.to_string().into(),
                            label: label(id),
                            selected: selected() == Some(id),
                            pinned: is_pinned,
                            closable: !is_pinned,
                            select: Rc::new(move || select(id)),
                            close: dismiss,
                        }
                    })
                    .collect()
            },
        )
    }

    pub(crate) fn strip(self) -> impl IntoElement {
        let tabs = computed(self.tabs);
        let grouped = computed(move || crate::store::dock::tabs_grouped(self.tool()));
        view()
            .min_w(px(0.))
            .flex_1()
            .flex_row()
            .items_center()
            .child(
                when(move || grouped.get(), move || self.grouped()).otherwise(move || {
                    scroll()
                        .horizontal()
                        .h(move || px(crate::theme::display::dock_header_height()))
                        .flex_1()
                        .min_w(px(0.))
                        .child(view().flex_row().items_center().child(each(
                            move || tabs.get(),
                            |id| *id,
                            move |id, _| self.item(id.get_untracked()),
                        )))
                }),
            )
            .child(when(
                move || tabs.with(|v| !v.is_empty()),
                move || {
                    let pinned = move || (self.selected)().is_some_and(self.pinned);
                    icon_button(
                        Lucide::Pin,
                        move || {
                            tr(if pinned() {
                                "run_tabs.unpin"
                            } else {
                                "run_tabs.pin"
                            })()
                        },
                        pinned,
                        move || {
                            if let Some(id) = (self.selected)() {
                                (self.toggle_pin)(id)
                            }
                        },
                    )
                    .test_id(&format!("{}-pin", self.prefix))
                },
            ))
            .child(dynamic(move || {
                let ids = tabs.get();
                let mut menu = icon_menu(Lucide::EllipsisVertical, "run_tabs.options", 26.);
                if ids.is_empty() {
                    menu = menu.child(menu_action(
                        tr("run_config.edit"),
                        crate::store::configurations::open,
                    ));
                }
                for id in ids {
                    menu = menu.child(icon_menu_radio_action(
                        move || (self.selected)() == Some(id),
                        move || (self.label)(id),
                        move || (self.select)(id),
                    ));
                }
                menu
            }))
    }
}

pub(crate) type Detach = (u64, fn(u64), fn(u64) -> bool);

pub(crate) fn confirm(
    prefix: &'static str,
    title: impl Fn() -> SharedString + 'static,
    cancel: fn(),
    stop: impl Fn() + 'static,
    can_stop: fn() -> bool,
    detach: Option<Detach>,
) -> impl IntoElement {
    let cancel_ref = element_ref();
    let focus = signal(false);
    cancel_ref.on_focus_in(move || focus.set(true));
    cancel_ref.on_focus_out(move || focus.set(false));
    effect(move || {
        if focus.get() {
            nsh_core::element::on_key_with(
                "escape",
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    for_focus: true,
                    ..Default::default()
                },
                move |_| cancel(),
            );
        }
    });
    nsh_core::element::after_render(move || cancel_ref.focus());
    view()
        .w_full()
        .flex_row()
        .items_center()
        .flex_wrap()
        .px_2()
        .py_1()
        .gap_1()
        .bg(|| theme().muted)
        .child(
            text(move || format!("{} · {}", tr("run_tabs.confirm")(), title()))
                .max_w(relative(1.))
                .truncate()
                .text_size(px(12.)),
        )
        .child(
            secondary_button(tr("run_tabs.cancel"), cancel)
                .element_ref(&cancel_ref)
                .test_id(&format!("{prefix}-cancel-close")),
        )
        .when_some(detach, |v, (id, action, enabled)| {
            v.child(
                secondary_button(tr("run_tabs.detach"), move || action(id))
                    .disabled(move || !enabled(id))
                    .test_id(&format!("{prefix}-detach")),
            )
        })
        .child(
            primary_button(tr("run_tabs.stop_close"), stop)
                .disabled(move || !can_stop())
                .test_id(&format!("{prefix}-stop-close")),
        )
}
