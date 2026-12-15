//! DevEco Studio 风格的启动欢迎页（对标截图布局，不含右侧 `⋮` 按钮）。

use nsh_base::{button, input, theme, title_bar};
use nsh_core::element::ImageSrc;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::{lucide_icon, secondary_button};
use crate::icons;
use crate::store::{self, WelcomeTab};

/// 欢迎访问启动页主视图。
pub fn welcome_screen() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(
            title_bar()
                .h(px(34.0))
                .w_full()
                .min_w(px(0.0))
                .px_3()
                .justify_center()
                .bg(move || theme().sidebar)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text("欢迎访问 Open-DevEco")
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                ),
        )
        .child(
            view()
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .flex_row()
                .child(welcome_sidebar())
                .child(welcome_content()),
        )
}

fn welcome_sidebar() -> impl IntoElement {
    let mut nav = view().w_full().flex_col().gap_0p5().py_2();
    for tab in WelcomeTab::ALL {
        let selected = move || store::welcome_tab() == tab;
        nav = nav.child(
            button()
                .selected(selected)
                .on_press(move || store::set_welcome_tab(tab))
                .w_full()
                .h(px(38.0))
                .px_6()
                .items_center()
                .justify_center()
                .bg(move || {
                    if selected() {
                        theme().primary
                    } else {
                        theme().sidebar
                    }
                })
                .hover(|s| {
                    s.bg(move || {
                        if selected() {
                            theme().primary
                        } else {
                            theme().sidebar_accent
                        }
                    })
                })
                .active(|s| s.opacity(0.85))
                .child(
                    view().w_full().child(
                        text(tab.label())
                            .text_size(px(14.0))
                            .line_height(LineHeight::Normal)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || {
                                if selected() {
                                    theme().primary_foreground
                                } else {
                                    theme().sidebar_foreground
                                }
                            }),
                    ),
                ),
        );
    }

    view()
        .w(px(230.0))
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
}

fn brand_header() -> impl IntoElement {
    view()
        .px_5()
        .pt_6()
        .pb_5()
        .flex_row()
        .items_center()
        .gap_3()
        .child(
            svg(ImageSrc::svg_markup(icons::APP_ICON_SVG))
                .w(px(36.0))
                .h(px(36.0)),
        )
        .child(
            view()
                .flex_col()
                .gap_0p5()
                .child(
                    text("Open-DevEco")
                        .text_size(px(14.0))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().sidebar_foreground),
                )
                .child(
                    text("0.1.0 Dev")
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
        .child(
            button()
                .accessibility_label("设置")
                .on_press(|| store::set_welcome_tab(WelcomeTab::Customize))
                .w(px(32.0))
                .h(px(32.0))
                .rounded(move || theme().radius)
                .items_center()
                .justify_center()
                .hover(|s| s.bg(move || theme().sidebar_accent))
                .active(|s| s.opacity(0.8))
                .child(lucide_icon(icons::SETTINGS, 16.0, move || {
                    color(theme().muted_foreground)
                })),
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
    view()
        .h(px(60.0))
        .w_full()
        .min_w(px(0.0))
        .px_6()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_2()
                .child(lucide_icon(icons::SEARCH, 15.0, move || {
                    color(theme().muted_foreground)
                }))
                .child(
                    input()
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(32.0))
                        .value(store::search_query)
                        .on_change(move |val: &str| store::set_search_query(val.to_owned()))
                        .placeholder("搜索项目")
                        .placeholder_color(|| color(theme().muted_foreground))
                        .caret_color(|| color(theme().primary))
                        .text_size(px(13.5))
                        .text_color(move || theme().foreground),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(secondary_button("新建项目", store::create_project_stub))
                .child(secondary_button("打开项目", store::open_project_dialog))
                .child(secondary_button("克隆仓库", store::clone_repo_stub)),
        )
}

fn projects_body() -> impl IntoElement {
    scroll().flex_1().w_full().min_w(px(0.0)).min_h(px(0.0)).child(
        view()
            .w_full()
            .min_w(px(0.0))
            .p_5()
            .flex_col()
            .gap_1()
            .child(when(
                move || store::filtered_recent_projects().is_empty(),
                || {
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .py_12()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(
                            text("暂无项目")
                                .text_size(px(14.0))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            text("点击右上角「打开项目」导入本地鸿蒙工程后，项目将显示在此处")
                                .text_size(px(12.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        )
                },
            ))
            .child(each(
                store::filtered_recent_projects,
                |item| item.path.clone(),
                |item, _| {
                    let project_path = item.get_untracked().path;
                    button()
                        .on_press(move || store::open_recent_project(project_path.as_str()))
                        .w_full()
                        .min_w(px(0.0))
                        .px_3()
                        .py_2p5()
                        .rounded(move || theme().radius)
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .hover(|s| s.bg(move || theme().accent))
                        .active(|s| s.opacity(0.85))
                        .child(
                            view()
                                .w(px(28.0))
                                .h(px(28.0))
                                .rounded(px(6.0))
                                .bg(move || theme().primary)
                                .items_center()
                                .justify_center()
                                .child(
                                    text(move || item.get().badge_letter)
                                        .text_size(px(13.0))
                                        .line_height(LineHeight::Normal)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().primary_foreground),
                                ),
                        )
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    text(move || item.get().name)
                                        .text_size(px(14.0))
                                        .line_height(LineHeight::Normal)
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().foreground),
                                )
                                .child(
                                    text(move || item.get().path)
                                        .text_size(px(12.5))
                                        .line_height(LineHeight::Normal)
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                },
            )),
    )
}

fn customize_panel() -> impl IntoElement {
    scroll().flex_1().w_full().min_w(px(0.0)).min_h(px(0.0)).child(
        view()
            .w_full()
            .min_w(px(0.0))
            .p_6()
            .flex_col()
            .gap_3()
            .child(
                text("自定义")
                    .text_size(px(16.0))
                    .line_height(LineHeight::Normal)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().foreground),
            )
            .child(info_card("外观与主题", "当前使用 DevEco 暗色语义主题系统（Dark 模式）"))
            .child(
                button()
                    .w_full()
                    .on_press(store::open_settings_modal)
                    .child(
                        view()
                            .w_full()
                            .p_4()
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
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        text("SDK 与工具链")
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
                            )
                            .child(
                                text("配置…")
                                    .text_size(px(12.5))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().primary),
                            ),
                    ),
            ),
    )
}

fn diagnose_panel() -> impl IntoElement {
    let mut list = view()
        .w_full()
        .min_w(px(0.0))
        .p_6()
        .flex_col()
        .gap_3()
        .child(
            text("诊断")
                .text_size(px(16.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || theme().foreground),
        );
    for (label, status) in store::backend_diagnostics() {
        list = list.child(info_card_owned(label, status));
    }
    scroll()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(list)
}

fn learn_panel() -> impl IntoElement {
    scroll().flex_1().w_full().min_w(px(0.0)).min_h(px(0.0)).child(
        view()
            .w_full()
            .min_w(px(0.0))
            .p_6()
            .flex_col()
            .gap_3()
            .child(
                text("学习")
                    .text_size(px(16.0))
                    .line_height(LineHeight::Normal)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(move || theme().foreground),
            )
            .child(info_card(
                "Open-DevEco 架构说明",
                "基于 Rust + NSH 跨平台 UI 与模块化 Crate 隔离架构（见仓库 AGENTS.md 与 DEPENDENCIES.md）",
            ))
            .child(info_card(
                "ArkTS 与工具链集成路线",
                "整合 ohos-rs/oxc-ark、@arkts/language-server、ohosvscode/project-detector、hdc_rs 与 arkts-dap",
            )),
    )
}

fn info_card(title: &'static str, desc: &'static str) -> impl IntoElement {
    info_card_owned(title.into(), desc.into())
}

fn info_card_owned(title: SharedString, desc: SharedString) -> impl IntoElement {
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
