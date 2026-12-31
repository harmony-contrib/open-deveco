//! Welcome screen, recent project groups, customization and sample imports.
mod customize;
mod health;
pub(crate) mod recent;
pub(crate) mod samples;
use nsh_base::{button, theme};
use nsh_core::prelude::*;
use nsh_core::{EllipsizeMode, LineHeight};
use open_deveco_core::LanguageToolchainReport;

use crate::controls::{
    app_icon, field_frame, hint_tooltip, icon_menu_action, icon_menu_action_detail, inline_input,
    item_background, lucide_icon, menu_divider, popup_menu, secondary_button,
    secondary_icon_button, section_header, version_badge, with_context_menu,
};
use crate::i18n::{tr, tr_string};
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
                .bg(|| theme().sidebar)
                .border_b_1()
                .border_color(|| theme().border)
                .child(
                    crate::controls::viewport::centered_title().child(
                        text(tr("app.welcome_title"))
                            .test_id("welcome-title")
                            .truncate()
                            .text_size(px(12.5))
                            .line_height(LineHeight::Normal)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(|| theme().foreground),
                    ),
                ),
        )
        .child(
            view()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .flex_row()
                .child(
                    when(move || compact.get(), || welcome_sidebar(true))
                        .otherwise(|| welcome_sidebar(false)),
                )
                .child(welcome_content()),
        )
        .child(crate::maintenance::settings_transfer())
}

fn welcome_sidebar(compact: bool) -> impl IntoElement {
    let mut nav = view()
        .w_full()
        .flex_col()
        .px(px(if compact { 4. } else { 12. }))
        .py_2();
    for tab in WelcomeTab::ALL {
        let icon = match tab {
            WelcomeTab::Projects => Lucide::FolderOpen,
            WelcomeTab::Customize => Lucide::SlidersHorizontal,
            WelcomeTab::Plugins => Lucide::Puzzle,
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
            .test_id(match tab {
                WelcomeTab::Plugins => "welcome.plugins",
                _ => tab.i18n_key(),
            })
            .accessibility_label(move || tab.label())
            .selected(selected)
            .on_press(move || store::set_welcome_tab(tab))
            .w_full()
            .min_h(px(36.0))
            .py_1()
            .px(px(22.))
            .rounded(px(4.))
            .cursor_pointer()
            .flex_row()
            .items_center()
            .justify_start()
            .gap_3()
            .bg(move || item_background(selected(), false))
            .hover(|s| s.bg(move || item_background(selected(), true)))
            .active(|s| s.opacity(0.85))
            .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring));
        nav = nav.child(if compact {
            action
                .child(lucide_icon(icon, 17.0, move || color(foreground())))
                .tooltip(hint_tooltip(move || tab.label()))
                .justify_center()
                .px_0()
        } else {
            action.child(
                text(move || tab.label())
                    .min_w(px(0.))
                    .flex_1()
                    .whitespace_normal()
                    .text_size(px(13.5))
                    .line_height(LineHeight::Normal)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(foreground),
            )
        });
    }

    // Keep the gear fixed even when navigation has to scroll.
    view()
        .test_id("welcome-sidebar")
        .w(px(if compact { 48. } else { 230. }))
        .flex_shrink_0()
        .h_full()
        .min_h(px(0.))
        .flex_col()
        .bg(|| theme().sidebar)
        .border_r_1()
        .border_color(|| theme().sidebar_border)
        .child(
            scroll().flex_1().min_h(px(0.)).w_full().child(
                view()
                    .w_full()
                    .flex_col()
                    .child((!compact).then(brand_header))
                    .child(nav),
            ),
        )
        .child(sidebar_footer(compact))
}

fn brand_version() -> String {
    let version = env!("CARGO_PKG_VERSION");
    if cfg!(debug_assertions) {
        nsh_core::t!("app.brand_version", version = version)
    } else {
        version.to_owned()
    }
}

fn brand_header() -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.))
        .px_6()
        .pt(px(26.))
        .pb_4()
        .flex_row()
        .items_center()
        .gap_3()
        .child(app_icon(28.0))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .flex_col()
                .gap_0p5()
                .child(
                    text(tr("app.brand_name"))
                        .w_full()
                        .min_w(px(0.))
                        .whitespace_normal()
                        .text_size(px(14.0))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().sidebar_foreground),
                )
                .child(
                    view()
                        .w_full()
                        .min_w(px(0.))
                        .tooltip(hint_tooltip(brand_version))
                        .child(
                            text(brand_version)
                                .test_id("welcome.brand_version")
                                .label(brand_version)
                                .w_full()
                                .min_w(px(0.))
                                .whitespace_normal()
                                .text_size(px(12.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(copy_about_link()),
        )
}

fn copy_about_link() -> impl IntoElement {
    button()
        .test_id("welcome.copy_about")
        .accessibility_label(tr("welcome.copy_about"))
        .on_press(crate::maintenance::copy_about)
        .max_w(relative(1.0))
        .min_w(px(0.))
        .px(px(0.))
        .py(px(0.))
        .rounded(px(3.))
        .cursor_pointer()
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(
            text(tr("welcome.copy_about"))
                .w_full()
                .min_w(px(0.))
                .whitespace_normal()
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .text_color(crate::theme::link),
        )
}

fn sidebar_footer(compact: bool) -> impl IntoElement {
    view()
        .flex_shrink_0()
        .px(px(if compact { 4. } else { 12. }))
        .py_2()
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
                        .min_h(px(32.0))
                        .py_1()
                        .px(px(if compact { 4. } else { 8. }))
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
                    Some(Lucide::FolderOpen),
                    tr("ide_maintenance.import"),
                    None,
                    crate::maintenance::import_settings,
                ))
                .child(icon_menu_action(
                    Some(Lucide::Save),
                    tr("ide_maintenance.export"),
                    None,
                    crate::maintenance::export_settings,
                ))
                .child(icon_menu_action(
                    Some(Lucide::RotateCcw),
                    tr("ide_maintenance.restore"),
                    None,
                    crate::maintenance::restore_settings,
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
                    Some(crate::icons::DEVICE_MANAGER_ICON),
                    tr("menu.open_device_manager"),
                    None,
                    crate::windows::device::open_online_manager,
                ))
                .child(icon_menu_action(
                    Some(Lucide::Smartphone),
                    tr("inline.emulators"),
                    None,
                    crate::windows::device::open_local_manager,
                ))
                .child(menu_divider())
                .child(icon_menu_action(
                    Some(Lucide::Activity),
                    tr("health.title"),
                    None,
                    || store::set_welcome_tab(WelcomeTab::Diagnose),
                ))
                .child(
                    if crate::maintenance::export_diagnostics_supported() {
                        icon_menu_action(
                            Some(Lucide::ArrowDownToLine),
                            tr("maintenance.export"),
                            None,
                            crate::maintenance::export,
                        )
                    } else {
                        icon_menu_action_detail(
                            Some(Lucide::ArrowDownToLine),
                            tr("maintenance.export"),
                            tr("maintenance.export_unavailable"),
                            || {},
                        )
                        .disabled(true)
                    }
                    .test_id("welcome.export_diagnostics"),
                )
                .child(
                    if crate::maintenance::update_check_supported() {
                        icon_menu_action(
                            Some(Lucide::RefreshCw),
                            tr("maintenance.check"),
                            None,
                            crate::maintenance::manual_check,
                        )
                    } else {
                        icon_menu_action_detail(
                            Some(Lucide::RefreshCw),
                            tr("maintenance.check"),
                            tr("maintenance.check_unavailable"),
                            || {},
                        )
                        .disabled(true)
                    }
                    .test_id("welcome.check_updates"),
                )
                .child(icon_menu_action(
                    Some(Lucide::ScrollText),
                    tr("maintenance.logs"),
                    None,
                    crate::maintenance::logs,
                ))
                .child(
                    icon_menu_action(
                        Some(Lucide::Info),
                        tr("welcome.copy_about"),
                        None,
                        crate::maintenance::copy_about,
                    )
                    .test_id("welcome.copy_about.menu"),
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
            move || store::welcome_tab() == WelcomeTab::Plugins,
            || crate::controls::viewport::horizontal(610., crate::plugins::settings_plugins()),
        ))
        .child(when(
            move || store::welcome_tab() == WelcomeTab::Diagnose,
            diagnose_panel,
        ))
        .child(when(
            move || store::welcome_tab() == WelcomeTab::Learn,
            learn_panel,
        ))
        .child(when(
            move || store::welcome_notice().is_some(),
            || {
                view()
                    .test_id("welcome-notice")
                    .flex_shrink_0()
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
                            .text_color(|| {
                                if store::welcome_tab() == WelcomeTab::Customize {
                                    theme().destructive
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                    )
            },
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
}

fn projects_top_bar() -> impl IntoElement {
    let small = signal(false);
    view()
        .on_layout(move |b: &Bounds<Points>| small.set(b.size.width.0 < 540.))
        .min_h(px(64.0))
        .py_2()
        .w_full()
        .min_w(px(0.0))
        .px(move || px(if small.get() { 8. } else { 12. }))
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            field_frame()
                .flex_1()
                .min_h(px(32.0))
                .py_1()
                .px_1()
                .gap_2()
                .border_color(|| theme().background)
                .child(lucide_icon(Lucide::Search, 15.0, move || {
                    color(theme().muted_foreground)
                }))
                .child(
                    inline_input()
                        .test_id("welcome-search")
                        .flex_1()
                        .min_w(px(0.0))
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
    let mut row = view()
        .min_w(px(0.0))
        .max_w(relative(1.0))
        .flex_shrink(1.)
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1p5();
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
        } else {
            secondary_button(tr(key), run)
                .min_w(px(72.))
                .min_h(px(26.))
                .py(px(3.))
                .max_w(relative(1.0))
                .flex_shrink(1.)
        };
        row = row.child(action.test_id(key));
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
                    .min_h(px(34.0))
                    .py_1()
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
                Some(Lucide::FolderPlus),
                tr("projects.new_group"),
                None,
                recent::new_group,
            ))
            .child(icon_menu_action(
                Some(Lucide::BookOpen),
                tr("samples.title"),
                None,
                samples::open,
            ))
            .child(menu_divider())
            .child(icon_menu_action(
                Some(Lucide::CircleMinus),
                tr("projects.clean"),
                None,
                recent::clean,
            )),
    )
}

fn quick_actions() -> impl IntoElement {
    let narrow = signal(false);
    view()
        .w_full()
        .px_3()
        .py_10()
        .flex_col()
        .items_center()
        .gap_5()
        .child(
            text(tr("welcome.no_projects"))
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(
            view()
                .w_full()
                .max_w(px(750.))
                .on_layout(move |b: &Bounds<Points>| narrow.set(b.size.width.0 < 620.))
                .flex_row()
                .flex_wrap()
                .justify_center()
                .gap_3()
                .children(
                    [
                        (
                            "new",
                            Lucide::Plus,
                            "welcome.new_project",
                            store::open_new_project_modal as fn(),
                        ),
                        (
                            "open",
                            Lucide::FolderOpen,
                            "welcome.open_project",
                            store::open_project_dialog,
                        ),
                        (
                            "clone",
                            Lucide::GitBranch,
                            "welcome.clone_repo",
                            store::clone_repo_stub,
                        ),
                        (
                            "samples",
                            Lucide::BookOpen,
                            "projects.browse_samples",
                            samples::open,
                        ),
                    ]
                    .map(|(id, glyph, key, run)| {
                        button()
                            .test_id(&format!("welcome.quick.{id}"))
                            .accessibility_label(tr(key))
                            .on_press(run)
                            .cursor_pointer()
                            .w(move || relative(if narrow.get() { 0.46 } else { 0.23 }))
                            .min_h(px(100.))
                            .p_2()
                            .gap_2()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .border_1()
                            .border_color(|| theme().border)
                            .rounded(px(8.))
                            .bg(|| theme().card)
                            .hover(|s| {
                                s.bg(|| theme().accent)
                                    .border_color(|| theme().ring.opacity(0.6))
                            })
                            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                            .child(lucide_icon(glyph, 24., || color(theme().ring)))
                            .child(
                                text(tr(key))
                                    .text_center()
                                    .text_size(px(13.))
                                    .line_height(LineHeight::Normal)
                                    .text_color(|| theme().foreground),
                            )
                            .into_element()
                    }),
                ),
        )
}

fn projects_body() -> impl IntoElement {
    let templates = store::recent_templates();
    scroll()
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .child(
            view()
                .w_full()
                .min_w(px(0.))
                .p_3()
                .flex_col()
                .gap_0p5()
                .child(when(
                    || {
                        store::search_query().trim().is_empty()
                            && store::filtered_recent_projects().is_empty()
                    },
                    quick_actions,
                ))
                .child(recent::list(templates)),
        )
}

fn api_status(summary: &store::RecentSummary) -> String {
    summary
        .apis
        .iter()
        .map(|(api, installed)| {
            let label = match installed {
                Some(open_deveco_core::HealthStatus::Passed) => "developer.sdk_available",
                Some(open_deveco_core::HealthStatus::Missing) => "developer.sdk_absent",
                Some(open_deveco_core::HealthStatus::Incomplete) => "health.incomplete",
                _ => "developer.sdk_unknown",
            };
            format!("API {api} · {}", tr(label)())
        })
        .collect::<Vec<_>>()
        .join(" / ")
}

fn recent_badges(path: SharedString) -> impl IntoElement {
    dynamic(move || {
        let summary = store::recent_summary(path.as_str())?;
        let mut badges = Vec::new();
        if let Some(model) = summary.model {
            badges.push(match model {
                open_deveco_core::ProjectModel::Stage => "Stage".to_owned(),
                open_deveco_core::ProjectModel::Fa => "FA".to_owned(),
            });
        }
        if !summary.apis.is_empty() {
            badges.push(api_status(&summary));
        }
        let missing = summary.missing();
        if let Some(branch) = summary.branch.filter(|s| !s.is_empty()) {
            badges.push(branch);
        }
        if badges.is_empty() {
            return None;
        }
        let detail: SharedString = badges.join("  ·  ").into();
        Some(
            view()
                .max_w(relative(0.76))
                .min_w(px(0.))
                .tooltip(hint_tooltip(detail.clone()))
                .child(
                    text(detail)
                        .min_w(px(0.))
                        .truncate()
                        .rounded(px(4.))
                        .px_1()
                        .text_size(px(11.))
                        .bg(|| theme().muted)
                        .text_color(move || {
                            if missing {
                                theme().destructive
                            } else {
                                theme().muted_foreground
                            }
                        }),
                ),
        )
    })
}

fn recent_project_row(
    name: impl IntoReactive<SharedString>,
    path: SharedString,
    badge: impl Fn() -> IconSpec + 'static,
    on_open: impl Fn() + 'static,
    on_remove: impl Fn() + 'static,
) -> impl IntoElement {
    let badge = computed(badge);
    let root = std::path::PathBuf::from(path.as_str());
    let name = name
        .into_reactive()
        .map(move |name| crate::controls::project_label(name, &root));
    let on_open: std::rc::Rc<dyn Fn()> = std::rc::Rc::new(on_open);
    let on_remove: std::rc::Rc<dyn Fn()> = std::rc::Rc::new(on_remove);
    let actions = recent::actions(path.clone(), on_open.clone(), on_remove.clone());
    let menu_items = recent::context_items(path.clone(), on_open.clone(), on_remove.clone());
    let check = path.clone();
    let display = open_deveco_core::path::display_path(std::path::Path::new(path.as_str()));
    let row = view()
        .group()
        .w_full()
        .min_w(px(0.0))
        .pr_3()
        .rounded(px(4.0))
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
                .py(px(9.))
                .rounded(px(4.0))
                .flex_row()
                .items_center()
                .gap_3()
                .active(|s| s.opacity(0.85))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(crate::controls::project_badge(name.clone(), path.clone()).self_start())
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_col()
                        .items_start()
                        .gap_0p5()
                        .child(
                            view()
                                .flex_row()
                                .w_full()
                                .min_w(px(0.))
                                .items_center()
                                .gap_2()
                                .child(
                                    text(name)
                                        .flex_1()
                                        .min_w(px(64.))
                                        .truncate()
                                        .text_size(px(13.5))
                                        .line_height(LineHeight::Points(px(20.0)))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground)
                                        .group_hover(|s| {
                                            s.text_color(move || theme().accent_foreground)
                                        }),
                                )
                                .child(when(
                                    move || badge.get().glyph != Lucide::FolderCode,
                                    move || {
                                        lucide_icon(
                                            move || badge.get().glyph,
                                            14.,
                                            move || color(badge.get().tone.color()),
                                        )
                                    },
                                ))
                                .child(recent_badges(path.clone())),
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
    customize::panel()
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

fn format_toolchain_diag_detail(report: &LanguageToolchainReport) -> SharedString {
    let paths = [
        report.compiler_path.as_ref(),
        report.package_manager_path.as_ref(),
        report.lsp_server_path.as_ref(),
    ]
    .into_iter()
    .flatten()
    .map(|p| p.display().to_string())
    .collect::<Vec<_>>();
    if paths.is_empty() {
        return tr("health.fix_tools")();
    }
    paths.join("\n").into()
}

fn diagnose_panel() -> impl IntoElement {
    let tools = computed(store::current_toolchain);
    scroll()
        .test_id("welcome.diagnostics")
        .flex_1()
        .w_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .child(
            view()
                .w_full()
                .min_w(px(0.))
                .px_5()
                .pt_5()
                .flex_col()
                .flex_shrink_0()
                .gap_4()
                .child(health::panel())
                .child(dynamic(move || {
                    let tools = tools.get();
                    untracked(|| diagnostic_services(&tools))
                }))
                // Include the last row's breathing room in the measured scroll extent.
                .child(view().h(px(16.)).flex_shrink_0()),
        )
}

fn diagnostic_services(tools: &open_deveco_core::ToolchainSettings) -> View {
    use store::SettingsPage;
    let services = app_services();
    let core = store::backend_diagnostics();
    let log_ready = !services.log.name().starts_with("fallback-");
    let available = core
        .iter()
        .filter(|(_, backend)| !backend.starts_with("fallback-"))
        .count()
        + usize::from(log_ready);
    let mut list = view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .child(section_header(
            tr("interaction.diag_core_section_title"),
            Some(version_badge(format!("{available}/{}", core.len() + 1)).into_element()),
        ));
    for (key, backend) in core {
        let ready = !backend.starts_with("fallback-");
        let page = match key {
            "diag.terminal" => SettingsPage::Terminal,
            "diag.build" => SettingsPage::Build,
            "diag.preview" | "diag.lsp" => SettingsPage::Sdk,
            _ => SettingsPage::Toolchains,
        };
        let detail = move || {
            if ready {
                backend.clone()
            } else if page == SettingsPage::Sdk {
                tr("health.fix_sdk")()
            } else {
                tr("health.unavailable")()
            }
        };
        list = list.child(diag_row(key, diag_icon_for_key(key), detail, ready, page));
    }
    let log_dir = services.log.log_dir();
    list = list.child(diag_row(
        "interaction.diag_log_title",
        Lucide::ScrollText,
        move || format!("{} · {}", store::log_level().as_str(), log_dir.display()).into(),
        log_ready,
        SettingsPage::Logging,
    ));

    let languages = [
        (
            "interaction.diag_cj",
            Lucide::Blocks,
            services.cj.detect_toolchain(None, tools),
        ),
        (
            "interaction.diag_rs",
            Lucide::Wrench,
            services.rs.detect_toolchain(None, tools),
        ),
        (
            "interaction.diag_cpp",
            Lucide::Cpu,
            services.cpp.detect_toolchain(None, tools),
        ),
    ];
    let installed = languages.iter().filter(|(_, _, r)| r.available).count();
    list = list.child(view().w_full().pt_4().child(section_header(
        tr("interaction.diag_toolchain_section_title"),
        Some(version_badge(format!("{installed}/{}", languages.len())).into_element()),
    )));
    for (key, icon, report) in languages {
        let ready = report.available;
        list = list.child(diag_row(
            key,
            icon,
            move || format_toolchain_diag_detail(&report),
            ready,
            SettingsPage::Languages,
        ));
    }
    list
}

fn diag_row(
    key: &'static str,
    icon: Lucide,
    detail: impl Fn() -> SharedString + Clone + 'static,
    ready: bool,
    page: store::SettingsPage,
) -> impl IntoElement {
    let expanded = signal(false);
    let mut row = view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .items_center()
        .gap_1()
        .child(
            button()
                .test_id(&format!("diagnostic.{key}"))
                .flex_1()
                .min_w(px(0.))
                .min_h(px(36.))
                .px_1()
                .gap_2()
                .flex_row()
                .items_center()
                .cursor_pointer()
                .rounded(px(4.))
                .selected(move || expanded.get())
                .expanded(move || Some(expanded.get()))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .on_press(move || expanded.update(|v| *v = !*v))
                .child(lucide_icon(
                    move || {
                        if expanded.get() {
                            Lucide::ChevronDown
                        } else {
                            Lucide::ChevronRight
                        }
                    },
                    13.,
                    || color(theme().muted_foreground),
                ))
                .child(lucide_icon(icon, 15., || color(theme().muted_foreground)))
                .child(
                    text(tr(key))
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(13.))
                        .text_color(|| theme().foreground),
                )
                .child(lucide_icon(
                    if ready { Lucide::Check } else { Lucide::X },
                    14.,
                    move || {
                        color(if ready {
                            crate::theme::success()
                        } else {
                            theme().destructive
                        })
                    },
                ))
                .child(
                    text(tr(if ready {
                        "interaction.diag_status_available"
                    } else {
                        "health.unavailable"
                    }))
                    .text_size(px(12.))
                    .text_color(move || {
                        if ready {
                            theme().muted_foreground
                        } else {
                            theme().destructive
                        }
                    }),
                ),
        );
    if !ready {
        row = row.child(health::repair(
            &format!("repair.{key}"),
            if page == store::SettingsPage::Sdk {
                "health.sdk_manager"
            } else {
                "welcome.configure_action"
            },
            move || store::select_settings_page(page),
        ));
    }
    view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .border_b_1()
        .border_color(|| theme().border)
        .child(row)
        .child(when(
            move || expanded.get(),
            move || {
                text(detail.clone())
                    .test_id(&format!("detail.{key}"))
                    .w_full()
                    .pl_6()
                    .pr_2()
                    .pb_2()
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground)
            },
        ))
}

#[derive(Clone, Copy, Default, PartialEq)]
enum HelpPage {
    #[default]
    Closed,
    Learn,
    Start,
    Diagnose,
}

pub(crate) fn show_start() {
    crate::projects::local::<HelpPage>().set(HelpPage::Start);
}

pub(crate) fn show_learn() {
    crate::projects::local::<HelpPage>().set(HelpPage::Learn);
}

pub(crate) fn show_diagnostics() {
    crate::projects::local::<HelpPage>().set(HelpPage::Diagnose);
}

pub(crate) fn help_open() -> bool {
    crate::projects::local::<HelpPage>().get() != HelpPage::Closed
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
        help_open,
        move |open| {
            if !open {
                page.set(HelpPage::Closed)
            }
        },
        move || {
            crate::windows::dismiss_inline_on_escape(move || page.set(HelpPage::Closed));
            view()
                .flex_1()
                .w_full()
                .h_full()
                .flex_col()
                .bg(|| theme().background)
                .child(
                    when(
                        move || page.get() == HelpPage::Diagnose,
                        || {
                            crate::windows::window_title_bar(
                                Lucide::Activity,
                                tr("health.title"),
                                None,
                            )
                        },
                    )
                    .otherwise(|| {
                        crate::windows::window_title_bar(Lucide::BookOpen, tr("menu.help"), None)
                    }),
                )
                .child(when(move || page.get() == HelpPage::Learn, learn_panel))
                .child(when(move || page.get() == HelpPage::Start, learn::start))
                .child(when(
                    move || page.get() == HelpPage::Diagnose,
                    diagnose_panel,
                ))
        },
    )
}

mod learn;
use learn::panel as learn_panel;

#[cfg(test)]
mod tests {
    use nsh_core::platform::{ColorScheme, Os};
    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

    use super::*;

    const PROJECT_PATH: &str =
        "/projects/HarmonyOS/samples/application/feature/示例工程/HarmonyDemo";
    const DEMO_ALPHA: &str = "/workspace/alpha/DemoApp";
    const DEMO_BETA: &str = "/workspace/beta/DemoApp";

    static BADGE_MODE: AtomicU8 = AtomicU8::new(0);
    static BADGE_REVERSED: AtomicBool = AtomicBool::new(false);

    #[component]
    fn RecentProjectBadgesHarness() -> impl IntoElement {
        let mode = match BADGE_MODE.load(Ordering::Relaxed) {
            1 => open_deveco_core::ThemeMode::Dark,
            2 => open_deveco_core::ThemeMode::HighContrast,
            _ => open_deveco_core::ThemeMode::Light,
        };
        crate::theme::apply_test_theme(mode);
        crate::i18n::init_i18n(crate::LanguageOption::En);
        let (first, second) = if BADGE_REVERSED.load(Ordering::Relaxed) {
            (DEMO_BETA, DEMO_ALPHA)
        } else {
            (DEMO_ALPHA, DEMO_BETA)
        };
        view()
            .w_full()
            .h_full()
            .p_4()
            .flex_col()
            .gap_3()
            .bg(move || theme().background)
            .child(recent_project_row(
                "DemoApp",
                first.into(),
                || project_icon(None),
                || {},
                || {},
            ))
            .child(recent_project_row(
                "DemoApp",
                second.into(),
                || project_icon(None),
                || {},
                || {},
            ))
    }

    fn start_badge_harness(
        mode: u8,
        scheme: ColorScheme,
        reversed: bool,
    ) -> Result<Headless, String> {
        BADGE_MODE.store(mode, Ordering::Relaxed);
        BADGE_REVERSED.store(reversed, Ordering::Relaxed);
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<RecentProjectBadgesHarness>());
        config.viewport = Size::new(Points(720.0), Points(360.0));
        config.environment.os = Os::MacOs;
        config.environment.color_scheme = scheme;
        let mut app = Headless::start(config).expect("headless recent badge harness should start");
        app.wait_for("id:project-badge")?;
        app.wait_for(DEMO_ALPHA)?;
        app.wait_for(DEMO_BETA)?;
        Ok(app)
    }

    fn badge_background(app: &Headless, index: usize) -> Result<Option<u32>, String> {
        Ok(app
            .screen()
            .view_style(&format!("id:project-badge >> nth={index}"))?
            .and_then(|style| style.background_color))
    }

    #[test]
    fn recent_project_badges_keep_stable_path_colors_across_order_restart_and_themes()
    -> Result<(), String> {
        for (mode, scheme, label) in [
            (0u8, ColorScheme::Light, "light"),
            (1, ColorScheme::Dark, "dark"),
            (2, ColorScheme::Dark, "high contrast"),
        ] {
            let app = start_badge_harness(mode, scheme, false)?;
            let alpha = badge_background(&app, 0)?;
            let beta = badge_background(&app, 1)?;
            assert!(
                alpha.is_some(),
                "{label}: badge should have a visible background"
            );
            assert!(
                beta.is_some(),
                "{label}: badge should have a visible background"
            );
            assert_ne!(
                alpha, beta,
                "{label}: same-named projects need distinct badge colors"
            );
            assert!(app.screen().shows(DEMO_ALPHA));
            assert!(app.screen().shows(DEMO_BETA));

            let reversed = start_badge_harness(mode, scheme, true)?;
            assert_eq!(
                badge_background(&reversed, 1)?,
                alpha,
                "{label}: reordering changed the first project's color"
            );
            assert_eq!(
                badge_background(&reversed, 0)?,
                beta,
                "{label}: reordering changed the second project's color"
            );

            let restarted = start_badge_harness(mode, scheme, false)?;
            assert_eq!(
                badge_background(&restarted, 0)?,
                alpha,
                "{label}: restarting changed the first project's color"
            );
            assert_eq!(
                badge_background(&restarted, 1)?,
                beta,
                "{label}: restarting changed the second project's color"
            );
        }
        Ok(())
    }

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
                "Clone Repository",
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
            for (id, label) in [
                ("welcome.new_project", new),
                ("welcome.open_project", open),
                ("welcome.clone_repo", clone),
            ] {
                let layout = app
                    .screen()
                    .layout(&format!("id:{id} >> {label}"))?
                    .unwrap();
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

    #[component]
    fn LiveDiagnostics() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        view()
            .size_full()
            .flex_col()
            .child(crate::controls::secondary_button("Update", || {
                store::set_ui_language(crate::LanguageOption::ZhCn);
                store::set_log_level(open_deveco_core::LogRecordLevel::Info);
            }))
            .child(untracked(|| {
                diagnostic_services(&store::current_toolchain())
            }))
    }

    #[test]
    fn expanded_diagnostics_track_locale_and_log_level_without_collapsing() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig {
            viewport: Size::new(px(800.), px(920.)),
            ..EngineConfig::new(nsh_testing::windowed_root::<LiveDiagnostics>())
        })
        .expect("Live diagnostics");
        let log = "id:diagnostic.interaction.diag_log_title";
        let dir = open_deveco_core::AppPaths::discover().log_dir;
        app.wait_for(log)?;
        app.press(log)?;
        app.wait_for(&format!("error · {}", dir.display()))?;
        app.press("id:diagnostic.diag.lsp")?;
        app.wait_for("Select a complete SDK or install the missing components.")?;
        app.press("Update")?;
        app.wait_for("请选择完整的 SDK 或安装缺失组件。")?;
        app.wait_for(&format!("info · {}", dir.display()))?;
        assert_eq!(app.screen().accessibility_state(log)?.expanded, Some(true));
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

        app.wait_for("语言与原生工具链 (CJ / Rust / C++)")?;
        app.wait_for("仓颉工具链 (Cangjie)")?;
        app.wait_for("Rust 鸿蒙工具链 (Rust)")?;
        app.wait_for("C/C++ 原生 NDK (C++)")?;
        app.wait_for("配置…")?;

        // The desktop app chooses its own initial window size. Resize the
        // actual window after mounting and let the first scan settle.
        app.wait_for("重新检测")?;
        app.set_viewport(Size::new(px(460.), px(360.)))?;
        let panel = "id:welcome.diagnostics";
        let area = app.screen().layout(panel)?.unwrap().bounds;
        assert!(
            area.bottom() <= px(360.) && area.size.height > px(0.),
            "{area:?}"
        );
        let last = "id:diagnostic.interaction.diag_cpp";
        assert!(app.screen().layout(last)?.unwrap().bounds.bottom() > area.bottom());
        let reveal = |app: &mut Headless, id: &str| -> Result<(), String> {
            let before = app.screen().layout(id)?.unwrap().bounds;
            if before.bottom() > area.bottom() {
                app.scroll(panel, before.bottom() - area.bottom() + px(12.))?;
            }
            let row = app.screen().layout(id)?.unwrap();
            assert!(
                !row.hidden && !row.clipped && row.bounds.size.height > px(0.),
                "{id} is not fully visible at {:?} in {area:?}",
                row.bounds
            );
            Ok(())
        };
        for key in [
            "diag.lsp",
            "diag.project",
            "diag.build",
            "diag.device",
            "diag.dap",
            "diag.preview",
            "diag.profiler",
            "diag.terminal",
            "interaction.diag_log_title",
            "interaction.diag_cj",
            "interaction.diag_rs",
            "interaction.diag_cpp",
        ] {
            reveal(&mut app, &format!("id:diagnostic.{key}"))?;
            reveal(&mut app, &format!("id:repair.{key}"))?;
        }
        app.press(last)?;
        let detail = "id:detail.interaction.diag_cpp";
        app.wait_for(detail)?;
        reveal(&mut app, detail)?;
        assert_eq!(app.screen().accessibility_state(last)?.expanded, Some(true));
        app.scroll(panel, px(-5000.))?;
        assert!(!app.screen().layout("id:health.export")?.unwrap().clipped);
        Ok(())
    }

    #[test]
    fn welcome_title_spans_both_panes_and_local_devices_open_without_a_project()
    -> Result<(), String> {
        for (width, height, rail) in [(920., 680., 230.), (640., 460., 48.)] {
            let mut config = EngineConfig::new(Root::of::<crate::App>());
            config.environment.os = Os::MacOs;
            config.viewport = Size::new(Points(width), Points(height));
            let mut app = Headless::start(config).unwrap();
            app.wait_for("id:welcome-options")?;
            app.set_viewport(Size::new(Points(width), Points(height)))?;
            let sidebar = app.screen().layout("id:welcome-sidebar")?.unwrap().bounds;
            let title = app.screen().layout("id:welcome-title")?.unwrap().bounds;
            assert!(title.bottom() <= sidebar.top());
            assert!((title.center().x.0 - width / 2.).abs() < 1.);
            assert_eq!(sidebar.bottom(), px(height));
            assert_eq!(sidebar.size.width, px(rail));
            let gear = app.screen().layout("id:welcome-options")?.unwrap().bounds;
            assert!(gear.bottom() <= px(height) && gear.right() <= px(rail));
            app.press("id:welcome-options")?;
            app.press("本地模拟器")?;
            app.wait_for("id:emulator.local")?;
            app.wait_for("暂无本地模拟器")?;
        }
        Ok(())
    }

    fn brand_version_text(lang: crate::LanguageOption) -> String {
        let version = env!("CARGO_PKG_VERSION");
        if cfg!(debug_assertions) {
            crate::i18n::startup_message(lang, "app.brand_version").replace("%{version}", version)
        } else {
            version.to_owned()
        }
    }

    fn brand_version_visible_count(screen: &nsh_testing::Screen, version: &str) -> usize {
        screen
            .texts()
            .into_iter()
            .filter(|text| text.trim() == version)
            .count()
    }

    static WELCOME_TEST_LOCALE: std::sync::Mutex<Option<crate::LanguageOption>> =
        std::sync::Mutex::new(None);

    #[component]
    fn LocalizedWelcomeRoot() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        let lang = WELCOME_TEST_LOCALE
            .lock()
            .unwrap()
            .unwrap_or(crate::LanguageOption::En);
        crate::i18n::init_i18n(lang);
        view().size_full().flex_col().child(
            view()
                .test_id("welcome-sidebar")
                .w(px(230.))
                .flex_shrink_0()
                .h_full()
                .flex_col()
                .child(brand_header())
                .child(view().test_id("welcome-options").w_full().h(px(20.))),
        )
    }

    #[test]
    fn welcome_brand_version_wraps_within_sidebar_at_all_scales_and_locales() -> Result<(), String>
    {
        for lang in [
            crate::LanguageOption::Ru,
            crate::LanguageOption::ZhCn,
            crate::LanguageOption::ZhTw,
        ] {
            *WELCOME_TEST_LOCALE.lock().unwrap() = Some(lang);
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<LocalizedWelcomeRoot>());
            config.viewport = Size::new(Points(980.0), Points(750.0));
            config.environment.os = Os::MacOs;
            let mut app = Headless::start(config).expect("start welcome screen");
            app.wait_for("id:welcome-options")?;
            let version = brand_version_text(lang);

            for scale in [1.0_f32, 1.5] {
                app.set_environment("welcome interface scale", |env| env.font_scale = scale)?;
                let label = format!("{lang:?} at {}%", scale * 100.);
                let scaled_font = 12.0 * scale;
                app.wait_until(
                    &format!("{label} brand version"),
                    std::time::Duration::from_secs(2),
                    |screen| {
                        screen.shows(&version)
                            && screen.layout_nodes().iter().any(|node| {
                                node.test_id.as_deref() == Some("welcome.brand_version")
                                    && node.text.as_ref().is_some_and(|text| {
                                        text.text.spans.first().is_some_and(|span| {
                                            (span.style.font_size.0 - scaled_font).abs() <= 0.5
                                        })
                                    })
                            })
                    },
                )?;

                let sidebar = app
                    .screen()
                    .layout("id:welcome-sidebar")?
                    .ok_or_else(|| format!("{label}: welcome sidebar missing"))?
                    .bounds;
                assert_eq!(sidebar.size.width, px(230.0), "{label}");
                let content_right = sidebar.right() - px(1.0);
                let layout = app
                    .screen()
                    .layout("id:welcome.brand_version")?
                    .ok_or_else(|| format!("{label}: brand version missing"))?;
                assert!(!layout.hidden, "{label}: brand version hidden");
                assert!(
                    !layout.clipped,
                    "{label}: brand version clipped at {:?}",
                    layout.bounds
                );
                assert!(
                    layout.bounds.left() >= sidebar.left()
                        && layout.bounds.right() <= content_right + px(0.5)
                        && layout.bounds.top() >= sidebar.top()
                        && layout.bounds.bottom() <= sidebar.bottom(),
                    "{label}: brand version {:?} escapes sidebar {sidebar:?}",
                    layout.bounds
                );

                let node = app
                    .screen()
                    .layout_nodes()
                    .into_iter()
                    .find(|node| node.test_id.as_deref() == Some("welcome.brand_version"))
                    .ok_or_else(|| format!("{label}: brand version layout node missing"))?;
                let text = node
                    .text
                    .ok_or_else(|| format!("{label}: brand version text layout missing"))?;
                assert_eq!(
                    text.text.text, version,
                    "{label}: brand version text must stay complete"
                );
                assert!(!text.text.no_wrap, "{label}: brand version must wrap");
                assert!(
                    text.content.right() <= content_right + px(0.5),
                    "{label}: brand version text {:?} escapes sidebar",
                    text.content
                );

                let accessible = app
                    .screen()
                    .accessibility(Some("id:welcome.brand_version"))?
                    .ok_or_else(|| format!("{label}: brand version accessibility missing"))?;
                assert_eq!(accessible.name, version, "{label}: accessible name");
                assert_eq!(
                    accessible.label.as_deref(),
                    Some(version.as_str()),
                    "{label}: accessible label"
                );

                assert_eq!(
                    brand_version_visible_count(app.screen(), &version),
                    1,
                    "{label}: brand version tooltip should start hidden"
                );
                app.hover("id:welcome.brand_version")?;
                app.wait_until(
                    &format!("{label} brand version tooltip"),
                    std::time::Duration::from_secs(2),
                    |screen| brand_version_visible_count(screen, &version) == 2,
                )?;
                app.hover("id:welcome-options")?;
                app.wait_until(
                    &format!("{label} brand version tooltip dismissed"),
                    std::time::Duration::from_secs(2),
                    |screen| brand_version_visible_count(screen, &version) == 1,
                )?;
            }
        }
        *WELCOME_TEST_LOCALE.lock().unwrap() = None;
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
        app.wait_for("本地模拟器")?;
        app.wait_for("导出诊断包")?;
        app.wait_for("开发环境诊断")?;
        app.press_key("escape")?;
        app.wait_for_gone("开发环境诊断", std::time::Duration::from_secs(1))?;

        app.wait_for("id:welcome.more_actions")?;
        app.press("id:welcome.more_actions")?;
        app.wait_for("新建项目分组…")?;
        app.wait_for("导入示例")?;
        Ok(())
    }

    #[test]
    fn welcome_options_menu_gates_update_check_when_service_is_absent() -> Result<(), String> {
        let _service_lock = crate::maintenance::SERVICE_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let _service = crate::maintenance::set_test_service(None);
        let mut config = EngineConfig::new(Root::of::<crate::App>());
        config.viewport = Size::new(Points(920.0), Points(680.0));
        let mut app = Headless::start(config).expect("start welcome options update test");

        app.wait_for("id:welcome-options")?;
        app.press("id:welcome-options")?;
        app.wait_for("id:welcome.export_diagnostics")?;
        assert!(!app.screen().enabled("id:welcome.export_diagnostics")?);
        app.wait_for("当前宿主不支持直接导出诊断包。请查看日志目录，或使用桌面版。")?;
        app.wait_for("id:welcome.check_updates")?;
        app.wait_for("检查更新…")?;
        app.wait_for("当前宿主不支持直接检查更新。请通过应用分发渠道更新，或使用桌面版。")?;
        assert!(!app.screen().enabled("id:welcome.check_updates")?);
        let item = app
            .screen()
            .accessibility(Some("id:welcome.check_updates"))?
            .ok_or_else(|| "welcome check updates item should expose accessibility".to_owned())?;
        assert!(item.disabled);
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:welcome.check_updates",
            std::time::Duration::from_secs(1),
        )?;
        drop(app);
        drop(_service);

        let _service =
            crate::maintenance::set_test_service(Some(std::sync::Arc::new(WelcomeUpdateService)));
        let mut config = EngineConfig::new(Root::of::<crate::App>());
        config.viewport = Size::new(Points(920.0), Points(680.0));
        let mut app = Headless::start(config).expect("start welcome options update present test");
        app.wait_for("id:welcome-options")?;
        app.press("id:welcome-options")?;
        app.wait_for("id:welcome.export_diagnostics")?;
        assert!(app.screen().enabled("id:welcome.export_diagnostics")?);
        assert!(
            app.screen()
                .layout("当前宿主不支持直接导出诊断包。请查看日志目录，或使用桌面版。")?
                .is_none()
        );
        app.wait_for("id:welcome.check_updates")?;
        assert!(app.screen().enabled("id:welcome.check_updates")?);
        assert!(
            app.screen()
                .layout("当前宿主不支持直接检查更新。请通过应用分发渠道更新，或使用桌面版。")?
                .is_none()
        );
        app.press("id:welcome.check_updates")?;
        app.wait_for_gone(
            "id:welcome.check_updates",
            std::time::Duration::from_secs(2),
        )?;
        app.wait_for("Open-DevEco 已是最新版本。")?;
        app.wait_for("id:maintenance.notice")?;
        app.settle();
        if app.window_ids().is_ok() {
            let focus_deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while !app
                .window_state("ide-maintenance")?
                .is_some_and(|state| state.focused)
            {
                if std::time::Instant::now() >= focus_deadline {
                    return Err("ide-maintenance notice window did not gain focus".to_owned());
                }
                let _ = app.next_change(std::time::Duration::from_millis(20));
            }
        }
        app.press_key("escape")?;
        app.wait_for_gone(
            "Open-DevEco 已是最新版本。",
            std::time::Duration::from_secs(2),
        )
    }

    #[component]
    fn WelcomeBrandHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::store::notices::start_clock();
        view()
            .size_full()
            .p_4()
            .bg(move || theme().sidebar)
            .child(brand_header())
            .child(crate::notices::stack())
    }

    fn assert_about_clipboard(text: &str, lang: crate::LanguageOption) {
        let expected = |key: &'static str| crate::i18n::startup_message(lang, key);
        assert!(text.contains(env!("CARGO_PKG_VERSION")), "{text}");
        assert!(
            text.contains(expected("maintenance.build").as_str()),
            "{text}"
        );
        assert!(
            text.contains(expected("maintenance.platform").as_str()),
            "{text}"
        );
        let profile = if cfg!(debug_assertions) {
            expected("maintenance.development")
        } else {
            expected("maintenance.release")
        };
        assert!(text.contains(profile.as_str()), "{text}");
        assert!(text.contains(std::env::consts::OS), "{text}");
        assert!(text.contains(std::env::consts::ARCH), "{text}");
        assert!(
            !text.contains('/') && !text.contains('\\'),
            "local path leaked into about text: {text}"
        );
    }

    #[test]
    fn welcome_copy_about_is_keyboard_accessible_and_reports_copy() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<WelcomeBrandHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(Points(260.0), Points(180.0));
        let mut app = Headless::start(config).expect("start welcome brand header harness");
        app.wait_for("id:welcome.copy_about")?;
        let node = app
            .screen()
            .accessibility(Some("id:welcome.copy_about"))?
            .ok_or_else(|| "copy about link should expose accessibility".to_owned())?;
        assert_eq!(node.name, "Copy About");
        app.press_key("tab")?;
        app.press_key("return")?;
        let text = app.screen().clipboard().unwrap_or_default().to_owned();
        assert_about_clipboard(&text, crate::LanguageOption::En);
        app.wait_for("About information copied to clipboard")
    }

    #[test]
    fn welcome_copy_about_copies_metadata_without_paths() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<crate::App>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(Points(920.0), Points(680.0));
        let mut app = Headless::start(config).expect("start welcome copy about");
        app.wait_for("id:welcome.copy_about")?;
        app.press("id:welcome.copy_about")?;
        let text = app.screen().clipboard().unwrap_or_default().to_owned();
        assert_about_clipboard(&text, crate::LanguageOption::ZhCn);
        app.wait_for(
            crate::i18n::startup_message(crate::LanguageOption::ZhCn, "maintenance.about_copied")
                .as_str(),
        )
    }

    #[test]
    fn welcome_copy_about_is_reachable_from_compact_options_menu() -> Result<(), String> {
        let mut config = EngineConfig::new(Root::of::<crate::App>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(Points(640.0), Points(460.0));
        let mut app = Headless::start(config).expect("start compact welcome copy about");
        app.wait_for("id:welcome-options")?;
        app.set_viewport(Size::new(Points(640.0), Points(460.0)))?;
        app.wait_until(
            "compact mode hides the brand header link",
            std::time::Duration::from_secs(2),
            |screen| {
                screen
                    .layout("id:welcome.copy_about")
                    .is_ok_and(|layout| layout.is_none())
            },
        )?;
        app.press("id:welcome-options")?;
        app.wait_for("id:welcome.copy_about.menu")?;
        app.press("id:welcome.copy_about.menu")?;
        let text = app.screen().clipboard().unwrap_or_default().to_owned();
        assert_about_clipboard(&text, crate::LanguageOption::ZhCn);
        app.wait_for(
            crate::i18n::startup_message(crate::LanguageOption::ZhCn, "maintenance.about_copied")
                .as_str(),
        )
    }

    struct WelcomeUpdateService;

    impl open_deveco_core::AppMaintenanceService for WelcomeUpdateService {
        fn check_update(
            &self,
            _: open_deveco_core::UpdateChannel,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<open_deveco_core::AppUpdateInfo>> {
            Ok(None)
        }

        fn export_bundle(
            &self,
            _: &[(String, String)],
        ) -> open_deveco_core::CoreResult<open_deveco_core::DiagnosticBundle> {
            Err(open_deveco_core::CoreError::NotImplemented(
                "diagnostic bundle",
            ))
        }

        fn take_crash_report(&self) -> Option<std::path::PathBuf> {
            None
        }

        fn memory_bytes(&self) -> Option<u64> {
            None
        }
    }
}
