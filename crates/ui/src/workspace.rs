//! Open-DevEco 主工作区界面布局（完全基于 NSH 原语与 `nsh_base`）。

use nsh_base::{editor, tabs, theme};
use nsh_core::element::ImageSrc;
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::LanguageId;

use crate::controls::{
    lucide_icon, panel_header, primary_icon_button, secondary_icon_button, status_pill, tab_item,
    toggle_chip,
};
use crate::icons;
use crate::store::{self, BottomTab, RightPanelTab};

/// 构建 IDE 主工作区内容树（所有界面区域通过信号响应式更新）。
pub fn workspace_shell() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(toolbar())
        .child(middle_area())
        .child(when(store::show_bottom_panel, bottom_dock))
        .child(status_bar())
}

fn toolbar() -> impl IntoElement {
    view()
        .h(px(44.0))
        .w_full()
        .px_3()
        .flex_row()
        .items_center()
        .justify_between()
        .bg(move || theme().card)
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            svg(ImageSrc::svg_markup(icons::APP_ICON_SVG))
                                .w(px(22.0))
                                .h(px(22.0)),
                        )
                        .child(
                            text("Open-DevEco")
                                .text_size(px(13.0))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().foreground),
                        ),
                )
                .child(
                    text(store::project_name)
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().muted_foreground),
                )
                .child(secondary_icon_button(
                    icons::ARROW_LEFT,
                    "欢迎页",
                    store::back_to_welcome,
                ))
                .child(toggle_chip(
                    "Explorer",
                    store::show_left_sidebar,
                    store::toggle_left_sidebar,
                ))
                .child(toggle_chip(
                    "Right Panel",
                    store::show_right_panel,
                    store::toggle_right_panel,
                ))
                .child(toggle_chip(
                    "Bottom Dock",
                    store::show_bottom_panel,
                    store::toggle_bottom_panel,
                )),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(status_pill(store::target_label))
                .child(status_pill(store::device_summary))
                .child(secondary_icon_button(
                    icons::REFRESH_CW,
                    "Sync",
                    store::trigger_sync,
                ))
                .child(secondary_icon_button(
                    icons::CHECK_CIRCLE,
                    "Lint",
                    store::trigger_lint,
                ))
                .child(primary_icon_button(
                    icons::PLAY,
                    "Build HAP",
                    store::trigger_build,
                ))
                .child(secondary_icon_button(
                    icons::BUG,
                    "Debug",
                    store::trigger_debug,
                )),
        )
}

fn middle_area() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .flex_row()
        .min_h(px(0.0))
        .child(when(store::show_left_sidebar, explorer_sidebar))
        .child(editor_pane())
        .child(when(store::show_right_panel, right_panel))
}

fn explorer_sidebar() -> impl IntoElement {
    let entries = store::files();
    let mut list = view().flex_1().flex_col().gap_1().p_2();
    for (idx, file) in entries.into_iter().enumerate() {
        let (badge, icon_glyph) = match file.language {
            LanguageId::ArkTs => ("ETS", icons::FILE_CODE),
            LanguageId::Json5 => ("J5", icons::BRACES),
            LanguageId::TypeScript => ("TS", icons::FILE_CODE),
            LanguageId::Cpp => ("C++", icons::FILE_CODE),
            LanguageId::Cangjie => ("CJ", icons::FILE_CODE),
        };
        let indent = px((file.depth * 10) as f32 + 8.0);
        let selected = move || store::active_file_index() == idx;
        let name = file.display_name.clone();

        list = list.child(
            nsh_base::button()
                .selected(selected)
                .on_press(move || store::select_file(idx))
                .w_full()
                .h(px(28.0))
                .pl(indent)
                .pr_2()
                .flex_row()
                .items_center()
                .justify_between()
                .rounded(move || theme().radius)
                .bg(move || {
                    if selected() {
                        theme().sidebar_accent
                    } else {
                        theme().sidebar
                    }
                })
                .hover(|s| s.bg(move || theme().sidebar_accent))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(lucide_icon(icon_glyph, 13.0, move || {
                            if selected() {
                                color(theme().sidebar_accent_foreground)
                            } else {
                                color(theme().muted_foreground)
                            }
                        }))
                        .child(
                            text(name)
                                .text_size(px(12.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || {
                                    if selected() {
                                        theme().sidebar_accent_foreground
                                    } else {
                                        theme().sidebar_foreground
                                    }
                                }),
                        ),
                )
                .child(
                    text(badge)
                        .text_size(px(12.5)).line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                ),
        );
    }

    view()
        .w(px(248.0))
        .h_full()
        .flex_col()
        .bg(move || theme().sidebar)
        .border_r_1()
        .border_color(move || theme().sidebar_border)
        .child(panel_header("PROJECT EXPLORER"))
        .child(scroll().flex_1().child(list))
}

fn editor_pane() -> impl IntoElement {
    let entries = store::files();
    let mut tab_row = tabs()
        .flex_row()
        .items_center()
        .gap_1()
        .p_1()
        .bg(move || theme().muted);

    for (idx, file) in entries.into_iter().enumerate() {
        let selected = move || store::active_file_index() == idx;
        tab_row = tab_row.child(tab_item(file.display_name, selected, move || {
            store::select_file(idx)
        }));
    }

    view()
        .flex_1()
        .h_full()
        .flex_col()
        .min_w(px(0.0))
        .bg(move || theme().background)
        .child(
            view()
                .h(px(36.0))
                .w_full()
                .px_2()
                .flex_row()
                .items_center()
                .justify_between()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(tab_row)
                .child(
                    text(store::active_file_path)
                        .text_size(px(12.5)).line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            editor()
                .flex_1()
                .value(move || Some(store::active_content()))
                .language(move || Some(store::active_editor_language()))
                .accessibility_label("Code Editor")
                .on_change(move |next: &SharedString| {
                    store::update_active_content(next.clone());
                }),
        )
}

fn right_panel() -> impl IntoElement {
    let mut tab_bar = tabs()
        .flex_row()
        .items_center()
        .gap_1()
        .p_1()
        .bg(move || theme().muted);
    for tab in RightPanelTab::ALL {
        let selected = move || store::active_right_tab() == tab;
        tab_bar = tab_bar.child(tab_item(tab.label(), selected, move || {
            store::set_right_tab(tab)
        }));
    }

    let body = view()
        .flex_1()
        .p_3()
        .child(when(
            move || store::active_right_tab() == RightPanelTab::Previewer,
            || {
                view()
                    .flex_1()
                    .flex_col()
                    .gap_3()
                    .child(
                        text("ArkUI Previewer (Placeholder)")
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        text(store::preview_state_label)
                            .text_size(px(12.5)).line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        view()
                            .h(px(240.0))
                            .w_full()
                            .rounded(move || theme().radius)
                            .border_1()
                            .border_color(move || theme().border)
                            .bg(move || theme().background)
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .child(text("Hello Open-DevEco").text_sm())
                            .child(
                                text("Preview Canvas Stub (NSH)")
                                    .text_size(px(12.5)).line_height(LineHeight::Normal)
                                    .text_color(move || theme().muted_foreground),
                            ),
                    )
                    .child(secondary_icon_button(
                        icons::PLAY,
                        "Start Preview",
                        store::trigger_preview,
                    ))
            },
        ))
        .child(when(
            move || store::active_right_tab() == RightPanelTab::Inspector,
            || {
                view()
                    .flex_col()
                    .gap_2()
                    .child(
                        text("ArkUI Layout Inspector (PLACEHOLDER-07)")
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        text("Pending hdckit / uitest dumpLayout tree integration.")
                            .text_size(px(12.5)).line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
        .child(when(
            move || store::active_right_tab() == RightPanelTab::Profiler,
            || {
                view()
                    .flex_col()
                    .gap_3()
                    .child(
                        text("Profiler (PLACEHOLDER-07)")
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        text("CPU / Heap / HiTrace pipeline adapter ready.")
                            .text_size(px(12.5)).line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(secondary_icon_button(
                        icons::ACTIVITY,
                        "Capture CPU",
                        store::trigger_profiler,
                    ))
            },
        ));

    view()
        .w(px(300.0))
        .h_full()
        .flex_col()
        .bg(move || theme().card)
        .border_l_1()
        .border_color(move || theme().border)
        .child(
            view()
                .h(px(36.0))
                .px_2()
                .justify_center()
                .border_b_1()
                .border_color(move || theme().border)
                .child(tab_bar),
        )
        .child(body)
}

fn bottom_dock() -> impl IntoElement {
    let mut tab_bar = tabs()
        .flex_row()
        .items_center()
        .gap_1()
        .p_1()
        .bg(move || theme().muted);
    for tab in BottomTab::ALL {
        let selected = move || store::active_bottom_tab() == tab;
        tab_bar = tab_bar.child(tab_item(tab.label(), selected, move || {
            store::set_bottom_tab(tab)
        }));
    }

    view()
        .h(px(180.0))
        .w_full()
        .flex_col()
        .bg(move || theme().card)
        .border_t_1()
        .border_color(move || theme().border)
        .child(
            view()
                .h(px(34.0))
                .px_2()
                .justify_center()
                .border_b_1()
                .border_color(move || theme().border)
                .child(tab_bar),
        )
        .child(when(
            move || store::active_bottom_tab() == BottomTab::BuildOutput,
            logs_panel,
        ))
        .child(when(
            move || store::active_bottom_tab() == BottomTab::Problems,
            problems_panel,
        ))
        .child(when(
            move || store::active_bottom_tab() == BottomTab::HiLog,
            hilog_panel,
        ))
        .child(when(
            move || store::active_bottom_tab() == BottomTab::Terminal,
            terminal_panel,
        ))
}

fn logs_panel() -> impl IntoElement {
    scroll().flex_1().child(
        view().p_3().flex_col().gap_1().child(each(
            move || {
                store::output_logs()
                    .into_iter()
                    .enumerate()
                    .collect::<Vec<_>>()
            },
            |(idx, _)| *idx,
            |item, _| {
                text(move || item.get().1)
                    .text_size(px(12.5)).line_height(LineHeight::Normal)
                    .text_color(move || theme().muted_foreground)
            },
        )),
    )
}

fn problems_panel() -> impl IntoElement {
    view().flex_1().p_3().child(when(
        move || store::diagnostics().is_empty(),
        || {
            text("No problems detected in active workspace.")
                .text_size(px(12.5)).line_height(LineHeight::Normal)
                .text_color(move || theme().foreground)
        },
    ))
}

fn hilog_panel() -> impl IntoElement {
    view().flex_1().p_3().child(
        text("HiLog stream waiting for connected HarmonyOS / OpenHarmony device...")
            .text_size(px(12.5)).line_height(LineHeight::Normal)
            .text_color(move || theme().muted_foreground),
    )
}

fn terminal_panel() -> impl IntoElement {
    view().flex_1().p_3().child(
        text("$ open-deveco terminal ready (nsh_base::terminal + portable-pty target)")
            .text_size(px(12.5)).line_height(LineHeight::Normal)
            .text_color(move || theme().muted_foreground),
    )
}

fn status_bar() -> impl IntoElement {
    view()
        .h(px(26.0))
        .w_full()
        .px_3()
        .flex_row()
        .items_center()
        .justify_between()
        .bg(move || theme().muted)
        .border_t_1()
        .border_color(move || theme().border)
        .child(
            text(store::status_message)
                .text_size(px(12.5)).line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .child(
                    text(move || format!("Lang: {}", store::active_language_label()))
                        .text_size(px(12.5)).line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    text("UI: NSH")
                        .text_size(px(12.5)).line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    text("GPL-3.0")
                        .text_size(px(12.5)).line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                ),
        )
}
