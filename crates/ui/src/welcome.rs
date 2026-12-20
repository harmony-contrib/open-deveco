//! Welcome screen, recent project groups, customization and sample imports.
mod health;
pub(crate) mod recent;
pub(crate) mod samples;
use nsh_base::{button, theme};
use nsh_core::prelude::*;
use nsh_core::{EllipsizeMode, LineHeight};
use open_deveco_core::LanguageToolchainReport;

use crate::controls::{
    app_icon, badge_pill, field_frame, hint_tooltip, icon_menu_action, inline_input,
    item_background, language_choices, log_choices, lucide_icon, menu_divider, popup_menu,
    primary_icon_button, secondary_icon_button, section_header, version_badge, with_context_menu,
};
use crate::i18n::{self, tr, tr_string};
use crate::icons::{IconSpec, Lucide, project_icon};
use crate::services::app_services;
use crate::store::{self, WelcomeTab};

/// 欢迎访问启动页主视图。
pub fn welcome_screen() -> impl IntoElement {
    let compact = signal(false);
    view()
        .on_layout(move |b: &Bounds<Points>| {
            compact.set(b.size.width.0 < 740. || b.size.height.0 < 394.)
        })
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(
            crate::controls::viewport::title_bar(34.)
                .bg(move || theme().sidebar)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    crate::controls::viewport::centered_title().child(
                        text(tr("app.welcome_title"))
                            .test_id("welcome-title")
                            .truncate()
                            .text_size(px(12.5))
                            .line_height(LineHeight::Normal)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().foreground),
                    ),
                ),
        )
        .child(
            view()
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .flex_row()
                .child(
                    when(move || compact.get(), || welcome_sidebar(true))
                        .otherwise(|| welcome_sidebar(false)),
                )
                .child(welcome_content()),
        )
}

fn welcome_sidebar(compact: bool) -> impl IntoElement {
    let mut nav = view()
        .w_full()
        .flex_col()
        .gap_1()
        .px(px(if compact { 4. } else { 12. }))
        .py_2();
    for tab in WelcomeTab::ALL {
        let icon = match tab {
            WelcomeTab::Projects => Lucide::FolderOpen,
            WelcomeTab::Customize => Lucide::SlidersHorizontal,
            WelcomeTab::Diagnose => Lucide::Activity,
            WelcomeTab::Learn => Lucide::BookOpen,
        };
        let selected = move || store::welcome_tab() == tab;
        let foreground = move || {
            if selected() {
                theme().sidebar_primary_foreground
            } else {
                theme().sidebar_foreground
            }
        };
        let action = button()
            .accessibility_label(move || tab.label())
            .selected(selected)
            .on_press(move || store::set_welcome_tab(tab))
            .w_full()
            .h(px(38.0))
            .px_3()
            .rounded(move || theme().radius)
            .cursor_pointer()
            .flex_row()
            .items_center()
            .justify_start()
            .gap_3()
            .bg(move || item_background(selected(), false))
            .hover(|s| s.bg(move || item_background(selected(), true)))
            .active(|s| s.opacity(0.85))
            .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
            .child(lucide_icon(icon, 16.0, move || color(foreground())));
        nav = nav.child(if compact {
            action
                .tooltip(hint_tooltip(move || tab.label()))
                .justify_center()
                .px_0()
        } else {
            action.child(
                text(move || tab.label())
                    .text_size(px(13.5))
                    .line_height(LineHeight::Normal)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(foreground),
            )
        });
    }

    if compact {
        return scroll()
            .h_full()
            .w(px(48.))
            .flex_shrink_0()
            .bg(|| theme().sidebar)
            .child(
                nav.child(
                    crate::controls::icon_button(
                        Lucide::Settings,
                        tr("welcome.settings_tooltip"),
                        || false,
                        store::open_preferences,
                    )
                    .w_full(),
                )
                .child(
                    crate::controls::icon_button(
                        Lucide::Puzzle,
                        tr("plugins.title"),
                        || false,
                        crate::plugins::open_manager,
                    )
                    .w_full(),
                ),
            )
            .into_element();
    }
    view()
        .w(px(230.0))
        .flex_shrink_0()
        .h_full()
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().sidebar)
        .border_r_1()
        .border_color(move || theme().sidebar_border)
        .child(brand_header())
        .child(nav)
        .child(view().flex_1())
        .child(sidebar_footer())
        .into_element()
}

fn brand_header() -> impl IntoElement {
    view()
        .px_6()
        .pt_6()
        .pb_5()
        .flex_row()
        .items_center()
        .gap_3()
        .child(app_icon(36.0))
        .child(
            view()
                .flex_col()
                .gap_0p5()
                .child(
                    text(tr("app.brand_name"))
                        .text_size(px(14.0))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().sidebar_foreground),
                )
                .child(
                    text(tr("app.brand_version"))
                        .text_size(px(12.0))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                ),
        )
}

fn sidebar_footer() -> impl IntoElement {
    view()
        .px_3()
        .py_3()
        .flex_row()
        .items_center()
        .gap_1()
        .child(
            popup_menu()
                .placement(Placement::Top)
                .trigger(
                    view()
                        .test_id("welcome-options")
                        .accessible(true)
                        .label(tr("welcome.settings_tooltip"))
                        .focusable(true)
                        .h(px(32.0))
                        .px_2()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .rounded(move || theme().radius)
                        .cursor_pointer()
                        .hover(|s| s.bg(move || theme().sidebar_accent))
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .tooltip(hint_tooltip(tr("welcome.settings_tooltip")))
                        .child(lucide_icon(Lucide::Settings, 16.0, move || {
                            color(theme().muted_foreground)
                        }))
                        .child(lucide_icon(Lucide::ChevronDown, 11.0, move || {
                            color(theme().muted_foreground)
                        })),
                )
                .child(icon_menu_action(
                    Some(Lucide::Settings),
                    tr("menu.settings"),
                    None,
                    store::open_preferences,
                ))
                .child(icon_menu_action(
                    Some(Lucide::CloudDownload),
                    tr("menu.sdk_manager"),
                    None,
                    store::open_sdk_settings,
                ))
                .child(icon_menu_action(
                    Some(Lucide::Wrench),
                    tr("menu.sdk_settings"),
                    None,
                    store::open_toolchain_settings,
                ))
                .child(icon_menu_action(
                    Some(Lucide::MonitorSmartphone),
                    tr("menu.open_device_manager"),
                    None,
                    store::open_device_window,
                ))
                .child(icon_menu_action(
                    Some(Lucide::Puzzle),
                    tr("plugins.title"),
                    None,
                    crate::plugins::open_manager,
                ))
                .child(menu_divider())
                .child(icon_menu_action(
                    Some(Lucide::Activity),
                    tr("health.title"),
                    None,
                    || store::set_welcome_tab(WelcomeTab::Diagnose),
                ))
                .child(icon_menu_action(
                    Some(Lucide::RefreshCw),
                    tr("maintenance.check"),
                    None,
                    crate::maintenance::manual_check,
                ))
                .child(icon_menu_action(
                    Some(Lucide::ScrollText),
                    tr("maintenance.logs"),
                    None,
                    crate::maintenance::logs,
                )),
        )
        .child(
            button()
                .accessibility_label(tr("plugins.title"))
                .cursor_pointer()
                .tooltip(hint_tooltip(tr("plugins.title")))
                .on_press(crate::plugins::open_manager)
                .h(px(32.0))
                .px_2()
                .flex_row()
                .items_center()
                .gap_1p5()
                .rounded(move || theme().radius)
                .hover(|s| s.bg(move || theme().sidebar_accent))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(lucide_icon(Lucide::Puzzle, 15.0, || {
                    color(theme().muted_foreground)
                }))
                .child(
                    text(tr("plugins.title"))
                        .text_size(px(12.0))
                        .text_color(|| theme().sidebar_foreground),
                ),
        )
}

fn welcome_content() -> impl IntoElement {
    view()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .h_full()
        .flex_col()
        .bg(move || theme().background)
        .child(when(
            move || store::welcome_tab() == WelcomeTab::Projects,
            projects_panel,
        ))
        .child(when(
            move || store::welcome_tab() == WelcomeTab::Customize,
            customize_panel,
        ))
        .child(when(
            move || store::welcome_tab() == WelcomeTab::Diagnose,
            diagnose_panel,
        ))
        .child(when(
            move || store::welcome_tab() == WelcomeTab::Learn,
            learn_panel,
        ))
}

fn projects_panel() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(projects_top_bar())
        .child(projects_body())
        .child(when(
            move || store::welcome_notice().is_some(),
            || {
                view()
                    .w_full()
                    .min_w(px(0.0))
                    .px_6()
                    .py_2()
                    .border_t_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().card)
                    .child(
                        text(move || store::welcome_notice().unwrap_or_default())
                            .text_size(px(12.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
}

fn projects_top_bar() -> impl IntoElement {
    let small = signal(false);
    view()
        .on_layout(move |b: &Bounds<Points>| small.set(b.size.width.0 < 540.))
        .h(px(68.0))
        .w_full()
        .min_w(px(0.0))
        .px(move || px(if small.get() { 8. } else { 24. }))
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            field_frame()
                .flex_1()
                .max_w(px(440.0))
                .h(px(34.0))
                .px_3()
                .gap_2()
                .bg(move || theme().card)
                .child(lucide_icon(Lucide::Search, 15.0, move || {
                    color(theme().muted_foreground)
                }))
                .child(
                    inline_input()
                        .test_id("welcome-search")
                        .flex_1()
                        .h(px(30.0))
                        .value(store::search_query)
                        .on_change(move |val: &str| store::set_search_query(val.to_owned()))
                        .placeholder(tr_string("welcome.search_placeholder"))
                        .text_size(px(13.0)),
                ),
        )
        .child(
            when(move || small.get(), || project_actions(true))
                .otherwise(|| project_actions(false)),
        )
}

fn project_actions(compact: bool) -> impl IntoElement {
    let mut row = view().flex_shrink_0().flex_row().items_center().gap_1p5();
    for (icon, key, run) in [
        (
            Lucide::Plus,
            "welcome.new_project",
            store::open_new_project_modal as fn(),
        ),
        (
            Lucide::FolderOpen,
            "welcome.open_project",
            store::open_project_dialog,
        ),
        (
            Lucide::GitBranch,
            "welcome.clone_repo",
            store::clone_repo_stub,
        ),
    ] {
        let action = if compact {
            crate::controls::icon_button(icon, tr(key), || false, run).w(px(30.))
        } else if key == "welcome.new_project" {
            primary_icon_button(icon, tr(key), run)
        } else {
            secondary_icon_button(icon, tr(key), run)
        };
        row = row.child(action.test_id(key).h(px(34.)));
    }
    row.child(
        popup_menu()
            .trigger(
                view()
                    .test_id("welcome.more_actions")
                    .accessible(true)
                    .label(tr("projects.more"))
                    .focusable(true)
                    .w(px(30.0))
                    .h(px(34.0))
                    .items_center()
                    .justify_center()
                    .rounded(move || theme().radius)
                    .cursor_pointer()
                    .hover(|s| s.bg(move || theme().accent))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .tooltip(hint_tooltip(tr("projects.more")))
                    .child(lucide_icon(Lucide::EllipsisVertical, 15.0, move || {
                        color(theme().muted_foreground)
                    })),
            )
            .child(icon_menu_action(
                Some(Lucide::CloudDownload),
                tr("menu.sdk_manager"),
                None,
                store::open_sdk_settings,
            ))
            .child(icon_menu_action(
                Some(Lucide::MonitorSmartphone),
                tr("menu.open_device_manager"),
                None,
                store::open_device_window,
            ))
            .child(icon_menu_action(
                Some(Lucide::Puzzle),
                tr("plugins.title"),
                None,
                crate::plugins::open_manager,
            ))
            .child(menu_divider())
            .child(icon_menu_action(
                Some(Lucide::Settings),
                tr("menu.settings"),
                None,
                store::open_preferences,
            )),
    )
}

fn projects_body() -> impl IntoElement {
    let templates = store::recent_templates();
    let list = scroll().flex_1().w_full().min_w(px(0.0)).min_h(px(0.0));
    list.child(
        view()
            .w_full()
            .min_w(px(0.0))
            .p_3()
            .flex_col()
            .gap_0p5()
            .child(when(
                move || store::filtered_recent_projects().is_empty(),
                || {
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .px_3()
                        .py_12()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(lucide_icon(Lucide::FolderOpen, 32.0, move || {
                            color(theme().muted_foreground)
                        }))
                        .child(
                            text(tr("welcome.no_projects"))
                                .text_size(px(14.0))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(tr("welcome.no_projects_hint"))
                                .text_center()
                                .text_size(px(12.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        )
                },
            ))
            .child(recent::list(templates)),
    )
}

fn recent_project_row(
    name: impl IntoReactive<SharedString>,
    path: SharedString,
    badge: impl Fn() -> IconSpec + 'static,
    on_open: impl Fn() + 'static,
    on_remove: impl Fn() + 'static,
) -> impl IntoElement {
    let badge = computed(badge);
    let on_open: std::rc::Rc<dyn Fn()> = std::rc::Rc::new(on_open);
    let on_remove: std::rc::Rc<dyn Fn()> = std::rc::Rc::new(on_remove);
    let actions = recent::actions(path.clone());
    let menu_items = recent::context_items(path.clone(), on_open.clone(), on_remove.clone());
    let check = path.clone();
    let display = open_deveco_core::path::display_path(std::path::Path::new(path.as_str()));
    let row = view()
        .group()
        .w_full()
        .min_w(px(0.0))
        .pr_3()
        .rounded(px(8.0))
        .flex_row()
        .items_center()
        .hover(|s| s.bg(move || theme().foreground.opacity(0.06)))
        .child(
            button()
                .on_press(move || on_open())
                .cursor_pointer()
                .tooltip(hint_tooltip(path.clone()))
                .flex_1()
                .min_w(px(0.0))
                .px_3()
                .py_2p5()
                .rounded(px(8.0))
                .flex_row()
                .items_center()
                .gap_3()
                .active(|s| s.opacity(0.85))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(
                    view()
                        .w(px(36.0))
                        .h(px(36.0))
                        .flex_shrink_0()
                        .rounded(px(9.0))
                        .bg(move || badge.get().tone.color().opacity(0.13))
                        .items_center()
                        .justify_center()
                        .child(lucide_icon(
                            move || badge.get().glyph,
                            20.0,
                            move || color(badge.get().tone.color()),
                        )),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_col()
                        .items_start()
                        .gap_0p5()
                        .child(
                            text(name)
                                .w_full()
                                .truncate()
                                .text_size(px(14.5))
                                .line_height(LineHeight::Points(px(20.0)))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground)
                                .group_hover(|s| s.text_color(move || theme().accent_foreground)),
                        )
                        .child(
                            text(move || {
                                if store::missing_recent(std::path::Path::new(check.as_str())) {
                                    format!("{} · {}", nsh_core::t!("projects.missing"), display)
                                } else {
                                    display.clone()
                                }
                            })
                            .w_full()
                            .number_of_lines(1u32)
                            .text_overflow(EllipsizeMode::Middle)
                            .text_size(px(12.5))
                            .line_height(LineHeight::Points(px(18.0)))
                            .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
        .child(actions)
        .child(
            button()
                .accessibility_label(tr("welcome.remove_recent"))
                .on_press(move || on_remove())
                .w(px(28.0))
                .h(px(28.0))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(move || theme().radius)
                .opacity(0.5)
                .group_hover(|s| s.opacity(1.0))
                .group_focus_within(|s| s.opacity(1.0))
                .hover(|s| s.bg(move || theme().foreground.opacity(0.1)))
                .active(|s| s.opacity(0.8))
                .focus_visible(|s| {
                    s.opacity(1.0)
                        .outline(px(2.0))
                        .outline_color(move || theme().ring)
                })
                .child(lucide_icon(Lucide::X, 14.0, move || {
                    color(theme().foreground)
                })),
        );
    with_context_menu(row, menu_items)
}

fn customize_panel() -> impl IntoElement {
    scroll()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p_6()
                .flex_col()
                .gap_3()
                .child(
                    text(tr("welcome.appearance_title"))
                        .text_size(px(16.0))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(crate::theme::selector(false))
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .p_4()
                        .rounded(move || theme().radius)
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .flex_col()
                        .gap_2p5()
                        .child(
                            view()
                                .flex_col()
                                .gap_1()
                                .child(
                                    text(tr("welcome.language_title"))
                                        .text_size(px(14.0))
                                        .line_height(LineHeight::Normal)
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text(tr("welcome.language_desc"))
                                        .text_size(px(12.5))
                                        .line_height(LineHeight::Normal)
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child(language_choices()),
                )
                .child(recent::customize())
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .p_4()
                        .rounded(move || theme().radius)
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .flex_col()
                        .gap_2p5()
                        .child(
                            view()
                                .flex_col()
                                .gap_1()
                                .child(
                                    text(tr("welcome.log_level_title"))
                                        .text_size(px(14.0))
                                        .line_height(LineHeight::Normal)
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text(tr("welcome.log_level_desc"))
                                        .text_size(px(12.5))
                                        .line_height(LineHeight::Normal)
                                        .text_color(move || theme().muted_foreground),
                                )
                                .child(
                                    text(store::log_dir_summary)
                                        .truncate()
                                        .text_size(px(11.5))
                                        .line_height(LineHeight::Normal)
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child(log_choices()),
                )
                .child(
                    button()
                        .w_full()
                        .min_w(px(0.0))
                        .p_4()
                        .rounded(move || theme().radius)
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .hover(|s| {
                            s.bg(move || theme().accent)
                                .border_color(move || theme().ring.opacity(0.6))
                        })
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .on_press(store::open_preferences)
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .child(
                                    view()
                                        .w(px(32.0))
                                        .h(px(32.0))
                                        .flex_shrink_0()
                                        .rounded(move || theme().radius)
                                        .bg(move || theme().muted)
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .items_center()
                                        .justify_center()
                                        .child(lucide_icon(Lucide::Settings, 15.0, move || {
                                            color(theme().muted_foreground)
                                        })),
                                )
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            text(tr("settings.title"))
                                                .w_full()
                                                .text_size(px(14.0))
                                                .line_height(LineHeight::Normal)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().foreground),
                                        )
                                        .child(
                                            text(tr("welcome.appearance_desc"))
                                                .w_full()
                                                .text_size(px(12.5))
                                                .line_height(LineHeight::Normal)
                                                .text_color(move || theme().muted_foreground),
                                        ),
                                ),
                        )
                        .child(lucide_icon(Lucide::ChevronRight, 15.0, move || {
                            color(theme().muted_foreground)
                        })),
                )
                .child(
                    button()
                        .w_full()
                        .min_w(px(0.0))
                        .p_4()
                        .rounded(move || theme().radius)
                        .bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().border)
                        .hover(|s| {
                            s.bg(move || theme().accent)
                                .border_color(move || theme().ring.opacity(0.6))
                        })
                        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .on_press(store::open_toolchain_settings)
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .child(
                                    view()
                                        .w(px(32.0))
                                        .h(px(32.0))
                                        .flex_shrink_0()
                                        .rounded(move || theme().radius)
                                        .bg(move || theme().muted)
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .items_center()
                                        .justify_center()
                                        .child(lucide_icon(Lucide::Wrench, 15.0, move || {
                                            color(theme().muted_foreground)
                                        })),
                                )
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            text(tr("welcome.toolchain_title"))
                                                .text_size(px(14.0))
                                                .line_height(LineHeight::Normal)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().foreground),
                                        )
                                        .child(
                                            text(store::toolchain_summary)
                                                .truncate()
                                                .text_size(px(12.5))
                                                .line_height(LineHeight::Normal)
                                                .text_color(move || theme().muted_foreground),
                                        ),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(
                                    text(tr("welcome.configure_action"))
                                        .text_size(px(12.5))
                                        .line_height(LineHeight::Normal)
                                        .text_color(move || theme().ring),
                                )
                                .child(lucide_icon(Lucide::ChevronRight, 14.0, move || {
                                    color(theme().ring)
                                })),
                        ),
                ),
        )
}

fn diag_icon_for_key(key: &str) -> Lucide {
    match key {
        "diag.lsp" => Lucide::CodeXml,
        "diag.project" => store::LeftToolTab::Project.icon(),
        "diag.build" => Lucide::Hammer,
        "diag.device" => Lucide::Smartphone,
        "diag.dap" => Lucide::Bug,
        "diag.preview" => store::RightPanelTab::Previewer.icon(),
        "diag.profiler" => store::BottomTab::Profiler.icon(),
        "diag.terminal" => Lucide::SquareTerminal,
        _ => Lucide::Server,
    }
}

fn diag_lang_title(which: &str) -> SharedString {
    tr(match which {
        "cj" => "interaction.diag_cj",
        "rs" => "interaction.diag_rs",
        _ => "interaction.diag_cpp",
    })()
}

fn format_toolchain_diag_detail(report: &LanguageToolchainReport) -> SharedString {
    let mut parts = vec![report.backend_name.clone()];
    if let Some(ref compiler) = report.compiler_path {
        parts.push(format!("compiler: {}", compiler.display()));
    }
    if let Some(ref pkg) = report.package_manager_path {
        parts.push(format!("tool: {}", pkg.display()));
    }
    if let Some(ref lsp) = report.lsp_server_path {
        parts.push(format!("lsp: {}", lsp.display()));
    }
    if parts.len() == 1 && !report.notes.is_empty() {
        parts.push(report.notes.clone());
    }
    parts.join(" · ").into()
}

fn diagnose_panel() -> impl IntoElement {
    let services = app_services();
    let toolchain = store::current_toolchain();

    let core_items = store::backend_diagnostics();
    let log_name = services.log.name();
    let log_detail: SharedString = format!(
        "{} · level={} · {}",
        log_name,
        services.log.level().as_str(),
        services.log.log_dir().display()
    )
    .into();
    let log_ready = !log_name.starts_with("fallback-");

    let core_ready_count = core_items
        .iter()
        .filter(|(_, status)| !status.starts_with("fallback-"))
        .count()
        + usize::from(log_ready);
    let core_total_count = core_items.len() + 1;

    let cj_report = services.cj.detect_toolchain(None, &toolchain);
    let rs_report = services.rs.detect_toolchain(None, &toolchain);
    let cpp_report = services.cpp.detect_toolchain(None, &toolchain);

    let lang_entries = [
        (Lucide::Blocks, "cj", cj_report),
        (Lucide::Wrench, "rs", rs_report),
        (Lucide::Cpu, "cpp", cpp_report),
    ];
    let lang_ready_count = lang_entries.iter().filter(|(_, _, r)| r.available).count();
    let lang_total_count = lang_entries.len();

    let total_modules = core_total_count + lang_total_count;
    let total_ready = core_ready_count + lang_ready_count;

    let mut core_list = view().w_full().min_w(px(0.0)).flex_col().gap_2();
    for (key, status) in core_items {
        let ready = !status.starts_with("fallback-");
        let badge = move || {
            if ready {
                tr("interaction.diag_status_loaded")()
            } else {
                tr("interaction.diag_status_stub")()
            }
        };
        core_list = core_list.child(diag_card(
            diag_icon_for_key(key),
            i18n::tr(key),
            status,
            ready,
            badge,
        ));
    }
    core_list = core_list.child(diag_card(
        Lucide::ScrollText,
        tr("interaction.diag_log_title"),
        log_detail,
        log_ready,
        move || {
            if log_ready {
                tr("interaction.diag_status_loaded")()
            } else {
                tr("interaction.diag_status_stub")()
            }
        },
    ));

    let mut lang_list = view().w_full().min_w(px(0.0)).flex_col().gap_2();
    for (icon, lang_key, report) in lang_entries {
        let available = report.available;
        let detail = format_toolchain_diag_detail(&report);
        lang_list = lang_list.child(diag_card(
            icon,
            move || diag_lang_title(lang_key),
            detail,
            available,
            move || -> SharedString {
                if available {
                    tr("interaction.diag_status_available")()
                } else {
                    nsh_core::t!("settings.not_detected").into()
                }
            },
        ));
    }

    scroll()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p_6()
                .flex_col()
                .gap_4()
                .child(health::panel())
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text(tr("welcome.diagnose"))
                                        .text_size(px(16.0))
                                        .line_height(LineHeight::Normal)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                )
                                .child(version_badge(format!("{total_ready} / {total_modules}"))),
                        )
                        .child(secondary_icon_button(
                            Lucide::Wrench,
                            tr("welcome.configure_action"),
                            store::open_toolchain_settings,
                        )),
                )
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .flex_col()
                        .gap_2()
                        .child(section_header(
                            tr("interaction.diag_core_section_title"),
                            Some(
                                version_badge(format!("{core_ready_count}/{core_total_count}"))
                                    .into_element(),
                            ),
                        ))
                        .child(core_list),
                )
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .flex_col()
                        .gap_2()
                        .child(section_header(
                            tr("interaction.diag_toolchain_section_title"),
                            Some(
                                version_badge(format!("{lang_ready_count}/{lang_total_count}"))
                                    .into_element(),
                            ),
                        ))
                        .child(lang_list),
                ),
        )
}

fn diag_card(
    icon: Lucide,
    title: impl IntoReactive<SharedString>,
    detail: impl IntoReactive<SharedString>,
    ready: bool,
    badge_text: impl IntoReactive<SharedString>,
) -> impl IntoElement {
    let status_badge = if ready {
        badge_pill(badge_text, crate::theme::success).into_element()
    } else {
        version_badge(badge_text).into_element()
    };

    view()
        .w_full()
        .min_w(px(0.0))
        .p_3p5()
        .rounded(move || theme().radius)
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_3()
                .child(
                    view()
                        .w(px(32.0))
                        .h(px(32.0))
                        .flex_shrink_0()
                        .rounded(move || theme().radius)
                        .bg(move || theme().muted)
                        .border_1()
                        .border_color(move || theme().border)
                        .items_center()
                        .justify_center()
                        .child(lucide_icon(icon, 15.0, move || {
                            if ready {
                                color(theme().ring)
                            } else {
                                color(theme().muted_foreground)
                            }
                        })),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_col()
                        .gap_0p5()
                        .child(
                            text(title)
                                .w_full()
                                .text_size(px(13.5))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(detail)
                                .w_full()
                                .text_size(px(12.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
        .child(view().flex_shrink_0().child(status_badge))
}

#[derive(Clone, Copy, Default, PartialEq)]
enum HelpPage {
    #[default]
    Closed,
    Learn,
    Diagnose,
}

pub(crate) fn show_learn() {
    crate::projects::local::<HelpPage>().set(HelpPage::Learn);
}

pub(crate) fn show_diagnostics() {
    crate::projects::local::<HelpPage>().set(HelpPage::Diagnose);
}

/// Keep the project's buffers open when help is invoked from the workspace.
pub(crate) fn help_window() -> impl IntoElement {
    let page = crate::projects::local::<HelpPage>();
    crate::windows::tool_window(
        "open-deveco-help",
        nsh_core::desktop::WindowKind::Normal,
        (760., 560.),
        move || {
            if page.get() == HelpPage::Diagnose {
                tr_string("health.title")()
            } else {
                tr_string("menu.help")()
            }
        },
        move || page.get() != HelpPage::Closed,
        move |open| {
            if !open {
                page.set(HelpPage::Closed)
            }
        },
        move || {
            view()
                .flex_1()
                .w_full()
                .h_full()
                .flex_col()
                .bg(|| theme().background)
                .child(crate::windows::window_title_bar(
                    Lucide::BookOpen,
                    move || {
                        if page.get() == HelpPage::Diagnose {
                            tr("health.title")()
                        } else {
                            tr("menu.help")()
                        }
                    },
                    None,
                ))
                .child(when(move || page.get() == HelpPage::Learn, learn_panel))
                .child(when(
                    move || page.get() == HelpPage::Diagnose,
                    diagnose_panel,
                ))
        },
    )
}

fn learn_panel() -> impl IntoElement {
    scroll()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p_6()
                .flex_col()
                .gap_3()
                .child(
                    text(tr("welcome.learn"))
                        .text_size(px(16.0))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(samples::learn())
                .child(info_card(
                    tr("welcome.learn_arch_title"),
                    tr("welcome.learn_arch_desc"),
                ))
                .child(info_card(
                    tr("welcome.learn_roadmap_title"),
                    tr("welcome.learn_roadmap_desc"),
                )),
        )
}

fn info_card(
    title: impl IntoReactive<SharedString>,
    desc: impl IntoReactive<SharedString>,
) -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .p_4()
        .rounded(move || theme().radius)
        .bg(move || theme().card)
        .border_1()
        .border_color(move || theme().border)
        .flex_col()
        .gap_1p5()
        .child(
            text(title)
                .w_full()
                .text_size(px(14.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground),
        )
        .child(
            text(desc)
                .w_full()
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
}

#[cfg(test)]
mod tests {
    use nsh_core::platform::{ColorScheme, Os};
    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;

    use super::*;

    const PROJECT_PATH: &str =
        "/projects/HarmonyOS/samples/application/feature/示例工程/HarmonyDemo";

    #[component]
    fn RecentProjectRowHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::ZhCn);
        let opened = signal(false);
        let removed = signal(false);

        view()
            .w_full()
            .h_full()
            .p_4()
            .flex_col()
            .gap_3()
            .bg(move || theme().background)
            .child(recent_project_row(
                "HarmonyDemo",
                PROJECT_PATH.into(),
                || project_icon(None),
                move || opened.set(true),
                move || removed.set(true),
            ))
            .child(text(move || {
                if opened.get() {
                    "opened=yes"
                } else {
                    "opened=no"
                }
            }))
            .child(text(move || {
                if removed.get() {
                    "removed=yes"
                } else {
                    "removed=no"
                }
            }))
    }

    #[test]
    fn recent_project_row_separates_open_and_remove_buttons() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(720.0), Points(360.0)),
            ..EngineConfig::new(nsh_testing::windowed_root::<RecentProjectRowHarness>())
        })
        .expect("headless recent row harness should start");

        app.wait_for("HarmonyDemo")?;
        app.wait_for(PROJECT_PATH)?;
        app.wait_for("移除")?;
        app.wait_for("opened=no")?;
        app.wait_for("removed=no")?;

        let open_layout = app
            .screen()
            .layout("HarmonyDemo")?
            .ok_or_else(|| "HarmonyDemo should have layout".to_owned())?;
        let remove_layout = app
            .screen()
            .layout("移除")?
            .ok_or_else(|| "移除 button should have layout".to_owned())?;
        assert!(
            remove_layout.bounds.origin.x > open_layout.bounds.origin.x,
            "remove button should sit to the right of project label: open={:?}, remove={:?}",
            open_layout.bounds,
            remove_layout.bounds
        );

        app.press("HarmonyDemo")?;
        app.wait_for("opened=yes")?;
        app.wait_for("removed=no")?;

        app.press("移除")?;
        app.wait_for("removed=yes")?;
        Ok(())
    }

    #[test]
    fn recent_project_row_keeps_long_paths_clear_of_remove_action() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<RecentProjectRowHarness>());
        config.viewport = Size::new(Points(360.0), Points(200.0));
        config.environment.os = Os::MacOs;
        config.environment.color_scheme = ColorScheme::Dark;
        let mut app = Headless::start(config).expect("headless recent row harness should start");
        app.wait_for(PROJECT_PATH)?;

        let name = app.screen().layout("HarmonyDemo")?.unwrap().bounds;
        let path = app.screen().layout(PROJECT_PATH)?.unwrap().bounds;
        let remove = app.screen().layout("移除")?.unwrap().bounds;
        assert_eq!(name.origin.x, path.origin.x);
        assert!(name.origin.y + name.size.height <= path.origin.y);
        assert!(path.size.width > Points(0.0));
        assert!(path.origin.x + path.size.width < remove.origin.x);
        assert!(remove.origin.x + remove.size.width <= Points(360.0));

        let path_text = app
            .screen()
            .layout_nodes()
            .into_iter()
            .filter_map(|node| node.text)
            .find(|layout| layout.text.text == PROJECT_PATH)
            .expect("project path should have a text layout");
        assert_eq!(path_text.text.max_lines, 1);
        assert_eq!(path_text.text.ellipsize, EllipsizeMode::Middle);

        let idle = app.screen().view_style("移除")?.unwrap().opacity;
        app.hover("HarmonyDemo")?;
        assert!(app.screen().view_style("移除")?.unwrap().opacity > idle);
        assert_eq!(remove, app.screen().layout("移除")?.unwrap().bounds);
        Ok(())
    }

    #[test]
    fn project_actions_fit_the_minimum_window_in_all_locales() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<crate::App>());
        config.viewport = Size::new(Points(840.0), Points(560.0));
        let mut app = Headless::start(config).expect("start welcome screen");
        app.wait_for("Open-DevEco")?;
        for (customize, language, projects, new, open, clone) in [
            (
                "自定义",
                "English",
                "Projects",
                "New Project",
                "Open",
                "Get from VCS",
            ),
            (
                "Customize",
                "Русский",
                "Проекты",
                "Создать проект",
                "Открыть",
                "Клонировать",
            ),
            (
                "Настройка",
                "繁體中文",
                "專案",
                "新建專案",
                "開啟專案",
                "複製儲存庫",
            ),
            (
                "自訂",
                "简体中文",
                "项目",
                "新建项目",
                "打开项目",
                "克隆仓库",
            ),
        ] {
            app.press(customize)?;
            app.press(language)?;
            app.press(projects)?;
            app.wait_for(new)?;
            let mut right = Points(230.0);
            for label in [new, open, clone] {
                let layout = app.screen().layout(label)?.unwrap();
                assert!(!layout.clipped, "{label} is clipped");
                assert!(
                    layout.bounds.origin.x > right,
                    "{label} overlaps its neighbor"
                );
                right = layout.bounds.origin.x + layout.bounds.size.width;
                assert!(right <= Points(840.0), "{label} exceeds the window");
            }
        }
        Ok(())
    }

    #[test]
    fn diagnose_panel_lists_all_backend_and_toolchain_diagnostics() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(Points(920.0), Points(720.0)),
            ..EngineConfig::new(Root::of::<crate::App>())
        })
        .expect("headless app should start");

        app.wait_for("Open-DevEco")?;
        app.press("诊断")?;

        app.wait_for("开发环境诊断")?;
        app.wait_for("导出诊断报告")?;
        app.wait_for("核心服务模块")?;
        app.wait_for("语言服务 (LSP)")?;
        app.wait_for("工程解析 (Project)")?;
        app.wait_for("构建流水线 (Build)")?;
        app.wait_for("设备管理 (HDC)")?;
        app.wait_for("调试器 (DAP)")?;
        app.wait_for("UI 预览 (Preview)")?;
        app.wait_for("性能分析 (Profiler)")?;
        app.wait_for("内置终端 (PTY)")?;
        app.wait_for("日志记录 (Log)")?;

        let _ = app.scroll("C/C++ Native NDK (C++)", Points(400.0));
        app.wait_for("语言与原生工具链 (CJ / Rust / C++)")?;
        app.wait_for("仓颉工具链 (Cangjie)")?;
        app.wait_for("Rust 鸿蒙工具链 (Rust)")?;
        app.wait_for("C/C++ Native NDK (C++)")?;
        app.wait_for("配置…")?;
        Ok(())
    }

    #[test]
    fn welcome_options_and_more_actions_expose_quick_menus() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<crate::App>());
        config.viewport = Size::new(Points(920.0), Points(680.0));
        let mut app = Headless::start(config).expect("start welcome menus");

        app.wait_for("id:welcome-options")?;
        app.press("id:welcome-options")?;
        app.wait_for("SDK 管理...")?;
        app.wait_for("设备管理器...")?;
        app.wait_for("开发环境诊断")?;
        app.press_key("escape")?;
        app.wait_for_gone("开发环境诊断", std::time::Duration::from_secs(1))?;

        app.wait_for("id:welcome.more_actions")?;
        app.press("id:welcome.more_actions")?;
        app.wait_for("SDK 管理...")?;
        app.wait_for("设备管理器...")?;
        Ok(())
    }
}
