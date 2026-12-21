//! Non-modal notifications and the workspace timeline.
use crate::{
    controls::{field_frame, hint_tooltip, icon_button, inline_input, lucide_icon, tool_title},
    i18n::tr,
    icons::Lucide,
    store::{
        self, BottomTab,
        notices::{self, Action, Level, Notice},
    },
};
use nsh_base::{Anchor, button, theme, toast, toast_stack};
use nsh_core::prelude::*;

fn action(n: &Notice, transient: bool) -> Option<AnyElement> {
    let id = n.id;
    let (key, run): (_, fn()) = match n.action? {
        Action::Output => ("interaction.output", || {
            if store::show_ohpm_window() {
                store::toggle_ohpm_window();
            }
            if !BottomTab::BuildOutput.visible() {
                store::select_bottom_stripe_tab(BottomTab::BuildOutput);
            }
        }),
        Action::ArkUiX => ("cross.title", store::arkui_x::open_settings),
        Action::Toolchain => ("interaction.tools", store::open_toolchain_settings),
        Action::LanguageToolchain => ("interaction.tools", || {
            store::select_settings_page(store::SettingsPage::Languages)
        }),
        Action::Git => ("vcs.open", || crate::plugins::vcs::graph::open(None)),
    };
    Some(
        link(key, move || {
            if transient {
                notices::dismiss(id);
            }
            run();
        })
        .into_element(),
    )
}

fn link(key: &'static str, run: impl Fn() + 'static) -> impl IntoElement {
    button()
        .test_id(key)
        .cursor_pointer()
        .tooltip(hint_tooltip(tr(key)))
        .on_press(run)
        .h(px(23.))
        .px_1()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(
            text(tr(key))
                .text_size(px(12.))
                .text_color(crate::theme::link),
        )
}

fn item(n: Notice, transient: bool) -> View {
    let (icon, key) = match n.level {
        Level::Success => (Lucide::CircleCheck, "interaction.success"),
        Level::Warning => (Lucide::TriangleExclamationPoint, "interaction.warning"),
        Level::Error => (Lucide::CircleX, "interaction.error"),
        Level::Info => (Lucide::Info, "interaction.info"),
    };
    let row = view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .gap_2()
        .items_start()
        .child(lucide_icon(icon, 16., move || {
            color(match n.level {
                Level::Error => theme().destructive,
                Level::Warning => crate::theme::warning(),
                Level::Success => crate::theme::success(),
                Level::Info => theme().ring,
            })
        }))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .flex_col()
                .items_start()
                .gap_1()
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(
                            text(move || {
                                let label = nsh_core::t!(key);
                                SharedString::from(if n.count > 1 {
                                    format!("{label} ×{}", n.count)
                                } else {
                                    label
                                })
                            })
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .flex_1(),
                        )
                        .child(
                            text(n.time.clone())
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                        ),
                )
                .child({
                    let msg = text(n.message.clone())
                        .text_size(px(12.5))
                        .w_full()
                        .min_w(px(0.));
                    if transient {
                        msg.number_of_lines(3)
                    } else {
                        msg
                    }
                })
                .child(action(&n, transient)),
        );
    if transient {
        row.child(
            icon_button(
                Lucide::X,
                tr("interaction.dismiss"),
                || false,
                move || notices::dismiss(n.id),
            )
            .test_id("notice-dismiss")
            .w(px(21.))
            .h(px(21.)),
        )
    } else {
        row
    }
}

pub(crate) fn stack() -> impl IntoElement {
    let window = nsh_core::element::desktop::current_window();
    let active = computed(move || window.state().is_none_or(|s| s.focused));
    let live = computed(move || {
        if active.get() {
            notices::live()
        } else {
            vec![]
        }
    });
    when(
        move || !live.with(Vec::is_empty),
        move || {
            cleanup(|| notices::pause(false));
            view()
                .absolute()
                .right(px(12.))
                .bottom(px(42.))
                .z_index(240)
                .w(px(332.))
                .max_w(relative(0.92))
                .pointer_events(PointerEvents::BoxNone)
                .child(
                    toast_stack()
                        .placement(Anchor::BottomRight)
                        .w_full()
                        .close_on_escape(false)
                        .on_expanded_change(|expanded: &bool| notices::pause(*expanded))
                        .child(each(
                            move || live.get(),
                            |(n, _)| (n.id, n.count),
                            move |entry, _| {
                                let n = entry.get_untracked().0;
                                toast()
                                    .test_id("notice-toast")
                                    .w_full()
                                    .p_3()
                                    .rounded(px(6.))
                                    .shadow_lg()
                                    .transition_status(move || entry.get().1)
                                    .accessibility_label(Some(n.message.clone()))
                                    .on_dismiss_request(move || notices::dismiss(n.id))
                                    .border_1()
                                    .border_color(|| theme().border)
                                    .bg(|| theme().popover)
                                    .text_color(|| theme().popover_foreground)
                                    .transition_all()
                                    .duration(160.)
                                    .starting_class("opacity-0 translate-y-2")
                                    .ending_class("opacity-0")
                                    .child(item(n, true))
                            },
                        )),
                )
        },
    )
}

pub(crate) fn timeline() -> impl IntoElement {
    let query = signal(String::new());
    let rows = computed(move || {
        let needle = query.get().trim().to_lowercase();
        notices::history()
            .into_iter()
            .filter(|n| n.message.to_lowercase().contains(&needle))
            .collect::<Vec<_>>()
    });
    view()
        .test_id("notifications")
        .w_full()
        .h_full()
        .flex_col()
        .min_h(px(0.))
        .bg(|| theme().card)
        .child(
            view()
                .w_full()
                .h(px(40.))
                .px_3()
                .flex_row()
                .items_center()
                .bg(|| theme().sidebar)
                .child(tool_title(Lucide::Bell, tr("interaction.notices")).flex_1())
                .child(icon_button(
                    Lucide::Minus,
                    tr("explorer.hide_right_panel"),
                    || false,
                    store::toggle_right_panel,
                )),
        )
        .child(
            view().px_3().py_2().child(
                field_frame()
                    .w_full()
                    .child(lucide_icon(Lucide::Search, 14., || {
                        color(theme().muted_foreground)
                    }))
                    .child(
                        inline_input()
                            .test_id("notification-filter")
                            .flex_1()
                            .h_full()
                            .placeholder(crate::i18n::tr_string("interaction.search"))
                            .value(move || query.get())
                            .on_change(move |v: &str| query.set(v.to_owned())),
                    ),
            ),
        )
        .child(
            view()
                .w_full()
                .px_3()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text(tr("interaction.timeline"))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(link("interaction.clear_all", notices::clear)),
        )
        .child(
            scroll().flex_1().w_full().min_h(px(0.)).child(
                view()
                    .w_full()
                    .p_3()
                    .flex_col()
                    .gap_2()
                    .child(when(
                        move || rows.with(Vec::is_empty),
                        || text(tr("interaction.empty")).text_size(px(12.)),
                    ))
                    .child(each(
                        move || rows.get(),
                        |n| (n.id, n.count),
                        |n, _| {
                            item(n.get_untracked(), false)
                                .p_2()
                                .rounded(px(4.))
                                .bg(|| theme().ring.opacity(0.08))
                        },
                    )),
            ),
        )
}
