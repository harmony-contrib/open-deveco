//! Non-modal notifications and the workspace timeline.
use crate::{
    controls::{
        field_frame, hint_tooltip, icon_button, inline_input, lucide_icon, scope_chip, tool_title,
    },
    i18n::tr,
    icons::Lucide,
    store::{
        self, BottomTab,
        notices::{self, Action, Level, Notice, NotificationGroup},
    },
};
use nsh_base::{Anchor, ButtonElement, button, theme, toast, toast_stack};
use nsh_core::prelude::*;
use std::collections::BTreeSet;

fn finish_action(id: u64, transient: bool, suggestion: bool, focus_return: Option<ElementRef>) {
    if suggestion {
        notices::handle(id);
        if let Some(panel) = focus_return {
            panel.focus();
        }
    } else {
        notices::mark_read(id);
        if transient {
            notices::dismiss(id);
        }
    }
}

fn action_link(
    action: Action,
    id: u64,
    transient: bool,
    suggestion: bool,
    focus_return: Option<ElementRef>,
) -> AnyElement {
    let action = match action {
        Action::Plugin {
            plugin_id,
            command,
            title,
        } => {
            let run = move || {
                finish_action(id, transient, suggestion, focus_return);
                crate::plugins::run_command(&plugin_id, &command);
            };
            return button()
                .test_id("plugin-action")
                .cursor_pointer()
                .tooltip(hint_tooltip(title.clone()))
                .on_press(run)
                .h(px(23.))
                .px_1()
                .rounded(px(4.))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .child(
                    text(title)
                        .text_size(px(12.))
                        .text_color(crate::theme::link),
                )
                .into_element();
        }
        other => other,
    };
    let (key, run): (_, fn()) = match action {
        Action::Output => ("interaction.output", || {
            if store::show_ohpm_window() {
                store::toggle_ohpm_window();
            }
            if !BottomTab::BuildOutput.visible() {
                store::select_bottom_stripe_tab(BottomTab::BuildOutput);
            }
        }),
        Action::CopyGuideLink => (
            "learn.copy_guide",
            crate::workspace::quick_start::copy_guide,
        ),
        Action::ArkUiX => ("cross.title", store::arkui_x::open_settings),
        Action::Toolchain => ("interaction.tools", store::open_toolchain_settings),
        Action::LanguageToolchain => ("interaction.tools", || {
            store::select_settings_page(store::SettingsPage::Languages)
        }),
        Action::Git => ("vcs.open", || crate::plugins::vcs::graph::open(None)),
        Action::Plugin { .. } => unreachable!("plugin action handled above"),
    };
    link(key, move || {
        finish_action(id, transient, suggestion, focus_return);
        run();
    })
    .into_element()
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

fn action_button(
    test_id: &str,
    label: impl Fn() -> SharedString + 'static,
    run: impl Fn() + 'static,
) -> ButtonElement {
    button()
        .test_id(test_id)
        .cursor_pointer()
        .h(px(23.))
        .px_1()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .on_press(run)
        .child(
            text(label)
                .text_size(px(12.))
                .text_color(crate::theme::link),
        )
}

fn time_badge(n: &Notice) -> View {
    let full_time = n.full_time.clone();
    let label = move || {
        SharedString::from(format!(
            "{}: {}",
            nsh_core::t!("interaction.recorded_at"),
            full_time
        ))
    };
    view()
        .test_id("notice-time")
        .accessible(true)
        .focusable(true)
        .flex_shrink_0()
        .rounded(px(3.))
        .px(px(2.))
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .label(label.clone())
        .tooltip(hint_tooltip(label))
        .child(
            text(n.time.clone())
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        )
}

fn bind_escape(field: ElementRef, on_escape: impl Fn() + 'static) -> Signal<bool> {
    let focused = signal(false);
    let on_escape = std::rc::Rc::new(on_escape);
    field.on_focus_in(move || focused.set(true));
    field.on_focus_out(move || focused.set(false));
    effect(move || {
        if focused.get() {
            let on_escape = on_escape.clone();
            nsh_core::element::on_key_with(
                "escape",
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    for_focus: true,
                    ..Default::default()
                },
                move |_| on_escape(),
            );
        }
    });
    focused
}

fn message_body(
    message: SharedString,
    is_long: bool,
    expanded: impl Fn() -> bool + Copy + 'static,
) -> impl IntoElement {
    dynamic(move || {
        let text_view = text(message.clone())
            .text_size(px(12.5))
            .w_full()
            .min_w(px(0.));
        if is_long && !expanded() {
            text_view.number_of_lines(3).into_element()
        } else {
            text_view.into_element()
        }
    })
}

fn item(n: Notice, transient: bool, focus_return: Option<ElementRef>) -> View {
    let suggestion = n.is_active_suggestion();
    let (icon, key) = match n.level {
        Level::Success => (Lucide::CircleCheck, "interaction.success"),
        Level::Warning => (Lucide::TriangleExclamationPoint, "interaction.warning"),
        Level::Error => (Lucide::CircleX, "interaction.error"),
        Level::Info => (Lucide::Info, "interaction.info"),
    };
    let id = n.id;
    let expanded = move || notices::is_expanded(id);
    let is_long = n.message.chars().count() > 120 || n.message.lines().count() > 3;
    let copy_message = n.message.to_string();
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
                        .child(when(
                            move || !transient && !n.read,
                            || {
                                view()
                                    .test_id("notice-unread")
                                    .accessible(true)
                                    .label(tr("interaction.unread"))
                                    .w(px(7.))
                                    .h(px(7.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(|| theme().ring)
                            },
                        ))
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
                        .child(time_badge(&n)),
                )
                .child(message_body(n.message.clone(), is_long, expanded))
                .child({
                    let mut actions_row = view()
                        .w_full()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2();
                    for action in n.actions.clone() {
                        actions_row = actions_row.child(action_link(
                            action,
                            id,
                            transient,
                            suggestion,
                            focus_return,
                        ));
                    }
                    if is_long {
                        actions_row = actions_row.child(action_button(
                            "notice-expand",
                            move || {
                                SharedString::from(if expanded() {
                                    nsh_core::t!("interaction.show_less")
                                } else {
                                    nsh_core::t!("interaction.show_more")
                                })
                            },
                            move || {
                                notices::toggle_expanded(id);
                            },
                        ));
                    }
                    actions_row = actions_row.child(action_button(
                        "notice-copy",
                        tr("interaction.copy"),
                        move || {
                            let message = copy_message.clone();
                            store::copy_text_to_clipboard(
                                &nsh_core::t!("interaction.copy_notice"),
                                message,
                            );
                        },
                    ));
                    if !transient && !n.read {
                        actions_row = actions_row.child(action_button(
                            "notice-mark-read",
                            tr("interaction.mark_read"),
                            move || notices::mark_read(id),
                        ));
                    }
                    if suggestion && !transient {
                        actions_row = actions_row.child(action_button(
                            "suggestion-dismiss",
                            tr("interaction.dismiss_suggestion"),
                            move || {
                                notices::handle(id);
                                if let Some(panel) = focus_return {
                                    panel.focus();
                                }
                            },
                        ));
                    }
                    actions_row
                }),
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

fn group_heading(group: NotificationGroup, test_prefix: &'static str) -> View {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            text(tr(group.label_key()))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().muted_foreground),
        )
        .child(
            scope_chip(
                move || {
                    SharedString::from(if notices::muted(group) {
                        nsh_core::t!("interaction.show_again")
                    } else {
                        nsh_core::t!("interaction.dont_show_again")
                    })
                },
                move || notices::muted(group),
                move || notices::toggle_muted(group),
            )
            .test_id(&format!("{test_prefix}-mute-{}", group.key())),
        )
}

fn grouped_rows(
    rows: &[Notice],
    test_prefix: &'static str,
    focus_return: Option<ElementRef>,
) -> View {
    let mut content = view().w_full().p_3().flex_col().gap_3();
    for group in NotificationGroup::ALL {
        let items = rows
            .iter()
            .filter(|n| n.group == group)
            .cloned()
            .collect::<Vec<_>>();
        if items.is_empty() {
            continue;
        }
        let mut section = view()
            .w_full()
            .flex_col()
            .gap_2()
            .child(group_heading(group, test_prefix));
        for n in items {
            let id = n.id;
            section = section.child(
                item(n, false, focus_return)
                    .test_id(&format!("notice-row-{id}"))
                    .p_2()
                    .rounded(px(4.))
                    .style_when(
                        move || notices::is_fresh(id),
                        |s| s.bg(|| theme().ring.opacity(0.08)),
                    ),
            );
        }
        content = content.child(section);
    }
    content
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
                                    .child(item(n, true, None))
                            },
                        )),
                )
        },
    )
}

pub(crate) fn timeline() -> impl IntoElement {
    let query = signal(String::new());
    let levels = signal(Level::ALL.into_iter().collect::<BTreeSet<_>>());
    let groups = signal(NotificationGroup::ALL.into_iter().collect::<BTreeSet<_>>());
    let panel_ref = element_ref();
    let filter_ref = element_ref();
    // Viewing the Timeline clears the unread bell once and highlights the
    // rows that were unread for this session; unmounting resets that view.
    crate::projects::after_render(notices::mark_viewed);
    cleanup(notices::end_view);
    let focus_request = notices::focus_request();
    effect(move || {
        if focus_request.get().0 {
            focus_request.set(notices::FocusRequest(false));
            crate::projects::after_render(move || panel_ref.focus());
        }
    });
    effect(move || {
        nsh_core::element::on_key_with(
            "mod+f",
            nsh_core::element::KeyOptions {
                when: nsh_core::keymap::When::Always,
                for_focus: true,
                ..Default::default()
            },
            move |_| filter_ref.focus(),
        );
    });
    let filter_focused = bind_escape(filter_ref, move || {
        query.set(String::new());
        panel_ref.focus();
    });
    effect(move || {
        nsh_core::element::on_key_with(
            "escape",
            nsh_core::element::KeyOptions {
                when: nsh_core::keymap::When::Always,
                ..Default::default()
            },
            move |_| {
                if crate::modals::is_open() || filter_focused.get_untracked() {
                    return;
                }
                if store::RightPanelTab::Notifications.visible() {
                    store::select_right_stripe_tab(store::RightPanelTab::Notifications);
                    if let Some((_, editor)) = crate::editor::editing::target().api() {
                        editor.focus();
                    }
                }
            },
        );
    });
    let toggle_level = move |level: Level| {
        levels.update(|selected| {
            if !selected.remove(&level) {
                selected.insert(level);
            }
        });
    };
    let toggle_group = move |group: NotificationGroup| {
        groups.update(|selected| {
            if !selected.remove(&group) {
                selected.insert(group);
            }
        });
    };
    let visible = computed(move || {
        let needle = query.get().trim().to_lowercase();
        let selected_levels = levels.get();
        let selected_groups = groups.get();
        notices::history()
            .into_iter()
            .filter(|n| n.message.to_lowercase().contains(&needle))
            .filter(|n| selected_levels.contains(&n.level) && selected_groups.contains(&n.group))
            .collect::<Vec<_>>()
    });
    let suggestions = computed(move || {
        visible.with(|rows| {
            rows.iter()
                .filter(|notice| notice.is_active_suggestion())
                .cloned()
                .collect::<Vec<_>>()
        })
    });
    let timeline_rows = computed(move || {
        visible.with(|rows| {
            rows.iter()
                .filter(|notice| !notice.is_active_suggestion())
                .cloned()
                .collect::<Vec<_>>()
        })
    });
    view()
        .test_id("notifications")
        .element_ref(&panel_ref)
        .focusable(true)
        .w_full()
        .h_full()
        .flex_col()
        .min_h(px(0.))
        .bg(|| theme().card)
        .child(
            crate::panels::on_header_double_click(
                view()
                    .test_id("notices.tool-header")
                    .w_full()
                    .h(move || px(crate::theme::display::dock_header_height()))
                    .px_3()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .bg(|| theme().sidebar),
            )
            .child(tool_title(Lucide::Bell, tr("interaction.notices")).flex_1())
            .child(when(
                move || notices::unread_count() > 0,
                || {
                    text(move || {
                        nsh_core::t!("interaction.unread_count", count = notices::unread_count())
                    })
                    .test_id("notification-unread")
                    .text_size(px(11.))
                    .text_color(|| theme().muted_foreground)
                },
            ))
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
                            .element_ref(&filter_ref)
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
                .pb_1()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    scope_chip(
                        tr("interaction.do_not_disturb"),
                        notices::dnd,
                        notices::toggle_dnd,
                    )
                    .test_id("notification-dnd")
                    .tooltip(hint_tooltip(tr("interaction.do_not_disturb_hint"))),
                )
                .child(link("interaction.mark_all_read", notices::mark_all_read))
                .child(link("interaction.clear_all", notices::clear)),
        )
        .child(
            view()
                .w_full()
                .px_3()
                .py_1()
                .flex_col()
                .gap_1()
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .flex_wrap()
                        .gap_1()
                        .child(
                            text(tr("interaction.severity"))
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                        )
                        .children(Level::ALL.map(|level| {
                            scope_chip(
                                tr(level.label_key()),
                                move || levels.get().contains(&level),
                                move || toggle_level(level),
                            )
                            .test_id(&format!("notification-level-{}", level.key()))
                        })),
                )
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .flex_wrap()
                        .gap_1()
                        .child(
                            text(tr("interaction.source"))
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                        )
                        .children(NotificationGroup::ALL.map(|group| {
                            scope_chip(
                                tr(group.label_key()),
                                move || groups.get().contains(&group),
                                move || toggle_group(group),
                            )
                            .test_id(&format!("notification-group-{}", group.key()))
                        })),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .flex_col()
                .child(when(
                    move || !suggestions.with(Vec::is_empty),
                    move || {
                        view()
                            .test_id("notification-suggestions")
                            .w_full()
                            .flex_col()
                            .flex_shrink_0()
                            .border_b_1()
                            .border_color(|| theme().border)
                            .child(
                                view().w_full().px_3().pt_2().pb_1().child(
                                    text(tr("interaction.suggestions"))
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::SEMIBOLD),
                                ),
                            )
                            .child(
                                scroll()
                                    .test_id("notification-suggestions-scroll")
                                    .w_full()
                                    .max_h(relative(0.45))
                                    .min_h(px(0.))
                                    .child(dynamic(move || {
                                        let rows = suggestions.get();
                                        grouped_rows(&rows, "suggestion", Some(panel_ref))
                                    })),
                            )
                    },
                ))
                .child(
                    view()
                        .w_full()
                        .px_3()
                        .py_1()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            text(tr("interaction.timeline"))
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD),
                        ),
                )
                .child(
                    scroll()
                        .test_id("notification-timeline-scroll")
                        .flex_1()
                        .w_full()
                        .min_h(px(0.))
                        .child(dynamic(move || {
                            let rows = timeline_rows.get();
                            if rows.is_empty() {
                                if suggestions.with(Vec::is_empty) {
                                    return view()
                                        .w_full()
                                        .p_3()
                                        .child(
                                            text(tr("interaction.empty"))
                                                .text_size(px(12.))
                                                .text_color(|| theme().muted_foreground),
                                        )
                                        .into_element();
                                }
                                return view().w_full().into_element();
                            }
                            grouped_rows(&rows, "notification", None).into_element()
                        })),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use nsh_testing::Headless;
    use std::time::Duration;

    #[component]
    fn TimelineHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        notices::set_dnd(false);
        notices::clear();
        notices::set_muted(NotificationGroup::Build, false);
        let day1 = chrono::Local
            .with_ymd_and_hms(2026, 12, 20, 9, 15, 10)
            .single()
            .expect("valid local timestamp");
        let day2 = chrono::Local
            .with_ymd_and_hms(2026, 12, 21, 9, 15, 42)
            .single()
            .expect("valid local timestamp");
        notices::post_at(Level::Info, "sync alpha", None, day1);
        notices::post_at(Level::Warning, "sync beta", None, day2);
        timeline()
    }

    #[test]
    fn timeline_exposes_full_timestamp_and_escape_clears_filter() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TimelineHarness>());
        config.viewport = nsh_engine::Size::new(px(420.), px(640.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("sync alpha")?;
        app.wait_for("sync beta")?;
        assert_eq!(app.screen().count("text:09:15")?, 2);
        assert_eq!(app.screen().count("id:notice-time")?, 2);
        app.wait_for("label:Recorded at: 2026-12-20 09:15:10")?;
        app.wait_for("label:Recorded at: 2026-12-21 09:15:42")?;

        app.type_text("id:notification-filter", "beta")?;
        app.wait_for_gone("sync alpha", Duration::from_secs(1))?;
        app.wait_for("sync beta")?;

        app.press_key("escape")?;
        app.wait_for("sync alpha")?;
        assert_eq!(app.screen().input_text("id:notification-filter")?, Some(""));

        app.press_key("mod+f")?;
        app.press_key("b")?;
        app.wait_for_gone("sync alpha", Duration::from_secs(1))?;
        assert_eq!(
            app.screen().input_text("id:notification-filter")?,
            Some("b")
        );
        app.press_key("escape")?;
        app.wait_for("sync alpha")?;
        assert_eq!(app.screen().input_text("id:notification-filter")?, Some(""));
        Ok(())
    }

    const LONG_MESSAGE: &str = "build failed again: the linker could not resolve ArkTS symbols, review the module build profile and retry the task after fixing every reported import, resource reference and native library dependency in this workspace";

    #[component]
    fn ControlHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::store::quick_preference(|prefs| {
            prefs.notifications = Default::default();
            prefs.notifications.do_not_disturb = true;
        });
        notices::clear();
        let day1 = chrono::Local
            .with_ymd_and_hms(2026, 12, 20, 9, 15, 10)
            .single()
            .expect("valid local timestamp");
        let day2 = chrono::Local
            .with_ymd_and_hms(2026, 12, 21, 9, 15, 42)
            .single()
            .expect("valid local timestamp");
        let day3 = chrono::Local
            .with_ymd_and_hms(2026, 12, 22, 9, 15, 42)
            .single()
            .expect("valid local timestamp");
        notices::post_at_in(
            NotificationGroup::Build,
            Level::Error,
            LONG_MESSAGE,
            None,
            day1,
        );
        notices::post_at_in(
            NotificationGroup::Git,
            Level::Info,
            "git sync done",
            None,
            day2,
        );
        notices::post_actions_at_in(
            NotificationGroup::Build,
            Level::Warning,
            "build warning",
            vec![Action::Git, Action::CopyGuideLink],
            day3,
        );
        crate::store::quick_preference(|prefs| {
            prefs.notifications.do_not_disturb = false;
        });
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || {
                    format!(
                        "dnd {} build-muted {} unread {} history {}",
                        notices::dnd(),
                        notices::muted(NotificationGroup::Build),
                        notices::unread_count(),
                        notices::history().len()
                    )
                })
                .test_id("notice-test-state"),
            )
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(
                        button()
                            .test_id("test-post-build")
                            .on_press(move || {
                                notices::post_at_in(
                                    NotificationGroup::Build,
                                    Level::Error,
                                    "muted build event",
                                    None,
                                    day1,
                                )
                            })
                            .child(text("Post build")),
                    )
                    .child(
                        button()
                            .test_id("test-post-git")
                            .on_press(move || {
                                notices::post_at_in(
                                    NotificationGroup::Git,
                                    Level::Info,
                                    "git event",
                                    None,
                                    day2,
                                )
                            })
                            .child(text("Post git")),
                    ),
            )
            .child(view().flex_1().min_h(px(0.)).child(timeline()))
            .child(crate::notices::stack())
    }

    fn start_control_harness() -> Result<Headless, String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<ControlHarness>());
        config.viewport = nsh_engine::Size::new(px(520.), px(760.));
        Headless::start(config).map_err(|error| error.to_string())
    }

    #[test]
    fn timeline_groups_filters_expands_and_mutes_sources() -> Result<(), String> {
        let mut app = start_control_harness()?;
        app.wait_for("dnd false build-muted false unread 0 history 3")?;
        app.wait_for("build warning")?;
        app.wait_for("git sync done")?;
        assert_eq!(app.screen().count("id:notice-expand")?, 1);
        assert_eq!(app.screen().count("id:vcs.open")?, 1);
        assert_eq!(app.screen().count("id:learn.copy_guide")?, 1);

        app.press("id:notice-expand")?;
        app.wait_for("Show less")?;
        app.press("id:notice-copy >> nth=0")?;
        assert_eq!(app.screen().clipboard(), Some("build warning"));

        app.press("id:notification-level-error")?;
        app.wait_for_gone("text:/build failed again/", Duration::from_secs(1))?;
        app.wait_for("git sync done")?;
        app.press("id:notification-level-error")?;
        app.wait_for("text:/build failed again/")?;

        app.press("id:notification-group-git")?;
        app.wait_for_gone("git sync done", Duration::from_secs(1))?;
        app.wait_for("build warning")?;
        app.press("id:notification-group-git")?;
        app.wait_for("git sync done")?;

        app.press("id:notification-level-warning")?;
        app.wait_for_gone("build warning", Duration::from_secs(1))?;
        app.press("id:notification-level-warning")?;
        app.wait_for("build warning")?;

        app.press("id:notification-mute-build")?;
        app.wait_for("dnd false build-muted true unread 0 history 3")?;
        app.press("id:test-post-build")?;
        std::thread::sleep(Duration::from_millis(120));
        app.wait_for("dnd false build-muted true unread 0 history 3")?;
        assert!(app.screen().layout("id:notice-toast")?.is_none());
        app.press("id:notification-mute-build")?;
        app.wait_for("dnd false build-muted false unread 0 history 3")?;
        app.press("id:test-post-build")?;
        app.wait_for("dnd false build-muted false unread 1 history 4")?;
        app.wait_for("muted build event")
    }

    #[component]
    fn SuggestionHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::store::quick_preference(|prefs| {
            prefs.notifications = Default::default();
            prefs.notifications.do_not_disturb = true;
        });
        notices::clear();
        let day1 = chrono::Local
            .with_ymd_and_hms(2026, 12, 20, 9, 15, 10)
            .single()
            .expect("valid local timestamp");
        let day2 = chrono::Local
            .with_ymd_and_hms(2026, 12, 21, 9, 15, 42)
            .single()
            .expect("valid local timestamp");
        let day3 = chrono::Local
            .with_ymd_and_hms(2026, 12, 22, 9, 15, 42)
            .single()
            .expect("valid local timestamp");
        notices::post_actions_at_in(
            NotificationGroup::Learn,
            Level::Info,
            "review guide",
            vec![Action::CopyGuideLink],
            day1,
        );
        notices::post_actions_at_in(
            NotificationGroup::Toolchain,
            Level::Warning,
            "configure toolchain",
            vec![Action::Toolchain],
            day2,
        );
        notices::post_at_in(
            NotificationGroup::Git,
            Level::Info,
            "sync alpha",
            None,
            day3,
        );
        crate::store::quick_preference(|prefs| {
            prefs.notifications.do_not_disturb = false;
        });
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || {
                    let history = notices::history();
                    let suggestions = history
                        .iter()
                        .filter(|notice| notice.is_active_suggestion())
                        .count();
                    format!(
                        "suggestions {suggestions} timeline {} history {} unread {}",
                        history.len() - suggestions,
                        history.len(),
                        notices::unread_count()
                    )
                })
                .test_id("suggestion-test-state"),
            )
            .child(view().flex_1().min_h(px(0.)).child(timeline()))
    }

    #[test]
    fn suggestions_handle_sync_empty_collapse_search_and_keep_records() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<SuggestionHarness>());
        config.viewport = nsh_engine::Size::new(px(520.), px(760.));
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;

        app.wait_for("suggestions 2 timeline 1 history 3 unread 0")?;
        app.wait_for("id:notification-suggestions")?;
        app.wait_for("review guide")?;
        app.wait_for("configure toolchain")?;
        app.wait_for("sync alpha")?;
        app.wait_for("label:Recorded at: 2026-12-20 09:15:10")?;
        app.wait_for("label:Recorded at: 2026-12-21 09:15:42")?;
        app.wait_for("label:Recorded at: 2026-12-22 09:15:42")?;
        assert_eq!(app.screen().count("id:notice-time")?, 3);
        let before = app
            .screen()
            .layout("id:notification-timeline-scroll")?
            .expect("timeline scroll")
            .bounds
            .size
            .height;

        // Searching filters both sections without dropping the underlying records.
        app.type_text("id:notification-filter", "review")?;
        app.wait_for_gone("sync alpha", Duration::from_secs(1))?;
        app.wait_for_gone("configure toolchain", Duration::from_secs(1))?;
        app.wait_for("review guide")?;
        app.press_key("escape")?;
        app.wait_for("sync alpha")?;
        app.wait_for("configure toolchain")?;
        app.wait_for("suggestions 2 timeline 1 history 3 unread 0")?;

        // Running a suggestion action marks it handled and returns it to the timeline.
        app.press("id:learn.copy_guide")?;
        app.wait_for("suggestions 1 timeline 2 history 3 unread 0")?;
        app.wait_for("review guide")?;
        app.wait_for("configure toolchain")?;
        app.wait_for("id:notification-suggestions")?;
        let guide = app.screen().clipboard().unwrap_or_default();
        assert!(guide.contains("ide-tools-overview"), "{guide}");

        // Dismissing the last suggestion collapses the empty suggestions area.
        app.press("id:suggestion-dismiss")?;
        app.wait_for("suggestions 0 timeline 3 history 3 unread 0")?;
        app.wait_for_gone("id:notification-suggestions", Duration::from_secs(1))?;
        app.wait_for("review guide")?;
        app.wait_for("configure toolchain")?;
        app.wait_for("sync alpha")?;
        let after = app
            .screen()
            .layout("id:notification-timeline-scroll")?
            .expect("timeline scroll")
            .bounds
            .size
            .height;
        assert!(
            after > before,
            "empty suggestions must not reserve timeline space: {before:?} -> {after:?}"
        );
        app.wait_for("label:Recorded at: 2026-12-20 09:15:10")?;
        assert_eq!(app.screen().count("id:notice-time")?, 3);

        // Handled suggestions remain searchable records and clearing restores everything.
        app.type_text("id:notification-filter", "review")?;
        app.wait_for_gone("sync alpha", Duration::from_secs(1))?;
        app.wait_for_gone("configure toolchain", Duration::from_secs(1))?;
        app.wait_for("review guide")?;
        app.press_key("escape")?;
        app.wait_for("sync alpha")?;
        app.wait_for("configure toolchain")?;
        app.wait_for("suggestions 0 timeline 3 history 3 unread 0")?;
        Ok(())
    }

    #[component]
    fn WorkspaceUnreadHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        if !crate::store::LeftToolTab::Project.visible() {
            crate::store::select_left_stripe_tab(crate::store::LeftToolTab::Project);
        }
        crate::store::update_active_content("unsaved".into());
        crate::store::quick_preference(|prefs| prefs.notifications = Default::default());
        notices::clear();
        crate::store::notices::start_clock();
        view()
            .size_full()
            .flex_col()
            .child(
                text(move || {
                    format!(
                        "{:?} {:?} {} {}",
                        crate::store::open_tabs(),
                        crate::store::active_file_index(),
                        crate::store::is_tab_dirty(0),
                        crate::store::active_content()
                    )
                })
                .test_id("workspace-buffer"),
            )
            .child(
                text(move || {
                    format!(
                        "unread {} history {}",
                        notices::unread_count(),
                        notices::history().len()
                    )
                })
                .test_id("notice-workspace-state"),
            )
            .child(
                button()
                    .test_id("test-post-live")
                    .focusable(false)
                    .on_press(|| {
                        notices::post_at(
                            Level::Info,
                            "live notification",
                            None,
                            chrono::Local::now(),
                        )
                    })
                    .child(text("Post live")),
            )
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(crate::workspace::workspace_shell()),
            )
            .child(crate::notices::stack())
            .child(crate::plugins::plugin_window())
    }

    #[test]
    fn unread_bell_highlights_timeline_and_escape_returns_editor_focus() -> Result<(), String> {
        use nsh_core::platform::{Idiom, Os};

        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<WorkspaceUnreadHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.wait_for("unread 0 history 0")?;
        app.wait_for("[0, 1] Some(0) true unsaved")?;
        app.wait_for("id:status-notifications")?;
        app.wait_for("id:stripe.tool.interaction.notices")?;
        assert!(
            app.screen()
                .layout("id:status.notifications.unread")?
                .is_none()
        );
        assert!(
            app.screen()
                .layout("id:stripe.notifications.unread")?
                .is_none()
        );

        // Hiding a transient toast must not mark its record as read.
        app.press("id:test-post-live")?;
        app.wait_for("unread 1 history 1")?;
        app.wait_for("id:notice-toast")?;
        app.wait_for("id:status.notifications.unread")?;
        app.wait_for("id:stripe.notifications.unread")?;
        app.press("id:notice-dismiss")?;
        app.wait_for_gone("id:notice-toast", Duration::from_secs(1))?;
        app.wait_for("unread 1 history 1")?;
        app.wait_for("id:status.notifications.unread")?;

        // Keyboard entry opens the Timeline, clears unread and highlights
        // the newly arrived record.
        app.press_key("mod+shift+p")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "notifications")?;
        app.wait_for("id:workbench.result-0 >> text:Notifications")?;
        app.press_key("enter")?;
        app.wait_for("id:notifications")?;
        app.wait_for("unread 0 history 1")?;
        app.wait_for_gone("id:status.notifications.unread", Duration::from_secs(1))?;
        app.wait_for_gone("id:stripe.notifications.unread", Duration::from_secs(1))?;
        assert!(app.screen().layout("id:notification-unread")?.is_none());
        assert!(app.screen().layout("id:notice-unread")?.is_none());
        let highlighted = app
            .screen()
            .view_style("id:notice-row-1")?
            .and_then(|style| style.background_color);
        assert!(
            highlighted.is_some(),
            "the newly arrived row must be highlighted"
        );

        // Clearing the open list also clears the icon; later arrivals while
        // open count as unread again, and another clear updates the icon.
        app.press("id:interaction.clear_all")?;
        app.wait_for("unread 0 history 0")?;
        app.wait_for_gone("id:status.notifications.unread", Duration::from_secs(1))?;
        app.wait_for_gone("id:stripe.notifications.unread", Duration::from_secs(1))?;
        app.press("id:test-post-live")?;
        app.wait_for("unread 1 history 1")?;
        app.wait_for("id:status.notifications.unread")?;
        app.wait_for("id:stripe.notifications.unread")?;
        app.wait_for("id:notification-unread")?;
        app.press("id:interaction.clear_all")?;
        app.wait_for("unread 0 history 0")?;
        app.wait_for_gone("id:status.notifications.unread", Duration::from_secs(1))?;
        app.wait_for_gone("id:stripe.notifications.unread", Duration::from_secs(1))?;

        app.press("id:test-post-live")?;
        app.wait_for("unread 1 history 1")?;
        app.wait_for("id:status.notifications.unread")?;

        // Escape closes the panel, returns focus to the editor, and leaves
        // the pending unread arrival for the next viewing.
        app.press_key("escape")?;
        app.wait_for_gone("id:notifications", Duration::from_secs(1))?;
        app.wait_for("unread 1 history 1")?;
        app.wait_for("id:status.notifications.unread")?;
        app.press_key("x")?;
        app.wait_for("[0, 1] Some(0) true xunsaved")?;

        app.press_key("mod+shift+p")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "notifications")?;
        app.wait_for("id:workbench.result-0 >> text:Notifications")?;
        app.press_key("enter")?;
        app.wait_for("id:notifications")?;
        app.wait_for("unread 0 history 1")?;
        app.wait_for_gone("id:status.notifications.unread", Duration::from_secs(1))?;
        assert!(
            app.screen()
                .view_style("id:notice-row-3")?
                .and_then(|style| style.background_color)
                .is_some(),
            "the pending row must be highlighted after reopening"
        );
        Ok(())
    }

    #[component]
    fn PluginNotificationHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::set_status_custom("Ready");
        notices::clear();
        notices::post_plugin(open_deveco_core::plugin::host::PluginNotification {
            plugin_id: "demo.tools".into(),
            generation: 1,
            group: "plugins".into(),
            severity: "success".into(),
            title: "Upload complete".into(),
            body: "All artifacts were published".into(),
            actions: vec![open_deveco_core::plugin::host::NotificationAction::new(
                "Open report",
                "demo.tools.report",
            )],
        });
        view()
            .size_full()
            .flex_col()
            .child(text(crate::store::status_message))
            .child(view().flex_1().min_h(px(0.)).child(timeline()))
            .child(crate::notices::stack())
    }

    #[test]
    fn plugin_notification_shows_action_and_revalidates_command_on_press() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            PluginNotificationHarness,
        >());
        config.viewport = nsh_engine::Size::new(px(520.), px(760.));
        let mut app = Headless::start(config).map_err(|error| error.to_string())?;
        app.wait_for("text:/Upload complete/")?;
        app.wait_for("Open report")?;
        app.press("id:plugin-action >> nth=1")?;
        app.wait_for("Plugins · This command is unavailable in the current context.")
    }

    #[test]
    fn dnd_records_without_toasts_and_mark_all_read_clears_unread() -> Result<(), String> {
        let mut app = start_control_harness()?;
        app.wait_for("dnd false build-muted false unread 0 history 3")?;
        app.press("id:notification-dnd")?;
        app.wait_for("dnd true build-muted false unread 0 history 3")?;
        app.press("id:test-post-git")?;
        app.wait_for("dnd true build-muted false unread 1 history 4")?;
        app.wait_for("git event")?;
        assert!(app.screen().layout("id:notice-toast")?.is_none());

        app.press("id:notification-dnd")?;
        app.wait_for("dnd false build-muted false unread 1 history 4")?;
        app.press("id:test-post-git")?;
        app.wait_for("id:notice-toast")?;
        app.wait_for("dnd false build-muted false unread 2 history 5")?;

        app.press("id:interaction.mark_all_read")?;
        app.wait_for("dnd false build-muted false unread 0 history 5")?;
        assert!(app.screen().layout("id:notification-unread")?.is_none());

        app.press("id:interaction.clear_all")?;
        app.wait_for("dnd false build-muted false unread 0 history 0")?;
        app.wait_for("No notifications")
    }
}
