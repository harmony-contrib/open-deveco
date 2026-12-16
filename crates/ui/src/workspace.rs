//! 经典 DevEco Studio 三栏工作区布局：
//! 顶部功能菜单栏 + 配置与运行调试工具栏；
//! 中部：左竖向工具条 + 左侧项目文件树 + 中间编辑器/底部工具面板 + 右侧辅助栏 + 右竖向工具条；
//! 底部：工具窗口快捷切换与全局状态栏。

use std::time::Duration;

use nsh_base::editor::{
    Editor, EditorApi, EditorCompletionItem, EditorCompletionKind, EditorCompletionRequest,
    EditorDecoration, EditorDefinitionRequest, EditorDefinitionTrigger, EditorDiagnostic,
    EditorDiagnosticSeverity, EditorGutterMark, EditorGutterPlacement, EditorHoverEvent,
    EditorOverviewRulerLane, EditorOverviewRulerMark, EditorPosition, EditorRange, EditorSelection,
};
use nsh_base::{Terminal, TerminalApi, TerminalEvent, editor, input, terminal, theme, title_bar};
use nsh_core::LineHeight;
use nsh_core::element::{ImageSrc, KeyOptions};
use nsh_core::keymap::When;
use nsh_core::prelude::*;
use open_deveco_core::{
    CompletionKind, DebugBackendKind, DebugSessionStatus, DeviceState, DiagnosticSeverity,
    HiLogLevel, LanguageId, LogRecordLevel,
};

use crate::controls::{
    bottom_stripe_button, config_chip, context_menu_action, context_submenu, icon_button,
    lucide_icon, menu_action, menu_divider, primary_button, primary_icon_button,
    secondary_button, secondary_icon_button, stripe_button, top_menu, with_context_menu,
};
use crate::i18n::{LanguageOption, tr, tr_string};
use crate::icons;
use crate::store::{
    self, BottomTab, CopyPathKind, LeftToolTab, OhpmTab, RightPanelTab, SplitDirection,
};

/// 构建经典 DevEco Studio 工作区布局。
pub fn workspace_shell() -> impl IntoElement {
    let always = KeyOptions {
        when: When::Always,
        ..KeyOptions::default()
    };
    let apple = nsh_core::element::apple_keys();
    if nsh_core::desktop::Shortcut::parse("ctrl+f4", apple).is_ok() {
        nsh_core::element::on_key_with("ctrl+f4", always, |_| store::close_active_tab());
    }
    if nsh_core::desktop::Shortcut::parse("mod+s", apple).is_ok() {
        nsh_core::element::on_key_with("mod+s", always, |_| store::save_active_file());
    }
    if nsh_core::desktop::Shortcut::parse("ctrl+alt+l", apple).is_ok() {
        nsh_core::element::on_key_with("ctrl+alt+l", always, |_| store::format_active_file());
    }
    let _watch_poll = set_interval(Duration::from_millis(500), store::poll_workspace_fs_changes);
    let _stream_poll = set_interval(Duration::from_millis(120), store::poll_runtime_streams);

    view()
        .relative()
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(menu_bar_row())
        .child(run_toolbar())
        .child(main_workspace_row())
        .child(bottom_tool_window_bar())
        .child(status_bar())
        .child(when(move || store::rename_target().is_some(), rename_modal))
        .child(when(store::show_new_entry_modal, new_entry_modal))
        .child(when(
            move || store::delete_target_rel().is_some(),
            delete_confirm_modal,
        ))
}

/// 顶部第一行：集成窗口标题与功能菜单栏（支持拖拽移动与双击最大化）。
fn menu_bar_row() -> impl IntoElement {
    title_bar()
        .h(px(34.0))
        .w_full()
        .min_w(px(0.0))
        .px_2p5()
        .justify_between()
        .bg(move || theme().sidebar)
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    svg(ImageSrc::svg_markup(icons::APP_ICON_SVG))
                        .w(px(18.0))
                        .h(px(18.0)),
                )
                .child(top_menu(
                    tr("menu.file"),
                    vec![
                        menu_action(tr("menu.open_project"), store::open_project_dialog)
                            .into_element(),
                        menu_action(tr("menu.new_project"), store::create_project_stub)
                            .into_element(),
                        menu_action(tr("menu.save_file"), store::save_active_file).into_element(),
                        menu_action(tr("menu.back_welcome"), store::back_to_welcome).into_element(),
                    ],
                ))
                .child(top_menu(
                    tr("menu.view"),
                    vec![
                        menu_action(tr("menu.toggle_explorer"), store::toggle_left_sidebar)
                            .into_element(),
                        menu_action(tr("menu.toggle_right_panel"), store::toggle_right_panel)
                            .into_element(),
                        menu_action(tr("menu.toggle_bottom_panel"), store::toggle_bottom_panel)
                            .into_element(),
                    ],
                ))
                .child(top_menu(
                    tr("menu.code"),
                    vec![
                        menu_action(tr("menu.code_lint"), store::trigger_lint).into_element(),
                        menu_action(tr("menu.code_format"), store::format_active_file)
                            .into_element(),
                    ],
                ))
                .child(top_menu(
                    tr("menu.build"),
                    vec![
                        menu_action(tr("menu.sync_project"), store::trigger_sync).into_element(),
                        menu_action(tr("menu.build_target"), store::trigger_build).into_element(),
                        menu_action(tr("menu.cycle_target"), store::cycle_build_target)
                            .into_element(),
                    ],
                ))
                .child(top_menu(
                    tr("menu.run"),
                    vec![
                        menu_action(tr("menu.run_entry"), store::trigger_run).into_element(),
                        menu_action(tr("menu.debug_entry"), store::trigger_debug).into_element(),
                    ],
                ))
                .child(top_menu(
                    tr("menu.tools"),
                    vec![
                        menu_action(tr("menu.sdk_settings"), store::open_settings_modal)
                            .into_element(),
                        menu_action(tr("menu.refresh_devices"), store::refresh_devices)
                            .into_element(),
                        menu_action(tr("menu.open_previewer"), store::trigger_preview)
                            .into_element(),
                        menu_action(tr("menu.open_profiler"), store::trigger_profiler)
                            .into_element(),
                        menu_divider().into_element(),
                        context_submenu(
                            Some(icons::SLIDERS_HORIZONTAL),
                            tr("menu.language"),
                            LanguageOption::ALL.into_iter().map(|lang| {
                                menu_action(lang.native_name(), move || {
                                    store::set_ui_language(lang);
                                })
                                .into_element()
                            }),
                        )
                        .into_element(),
                        context_submenu(
                            Some(icons::FILE_TEXT),
                            tr("menu.log_level"),
                            [
                                (LogRecordLevel::Error, "welcome.log_error"),
                                (LogRecordLevel::Warning, "welcome.log_warning"),
                                (LogRecordLevel::Info, "welcome.log_info"),
                            ]
                            .into_iter()
                            .map(|(lvl, key)| {
                                menu_action(tr(key), move || {
                                    store::set_log_level(lvl);
                                })
                                .into_element()
                            }),
                        )
                        .into_element(),
                    ],
                ))
                .child(top_menu(
                    tr("menu.help"),
                    vec![
                        menu_action(tr("menu.welcome_learn"), store::back_to_welcome).into_element(),
                    ],
                )),
        )
}

/// 顶部第二行：DevEco 4.1 经典导航面包屑 + 运行配置（模块 / 产物 / 设备）+ 运行调试按钮组。
fn run_toolbar() -> impl IntoElement {
    view()
        .h(px(36.0))
        .w_full()
        .min_w(px(0.0))
        .px_2p5()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .bg(move || theme().card)
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            scroll().horizontal().flex_1().min_w(px(0.0)).child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(each(
                        store::breadcrumb_segments,
                        |(seg, is_file)| format!("{}:{}", is_file, seg),
                        |item, index| {
                            let (seg, is_file) = item.get_untracked();
                            let idx = index.get_untracked();
                            view()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(when(
                                    move || idx > 0,
                                    || {
                                        lucide_icon(icons::CHEVRON_RIGHT, 11.5, move || {
                                            color(theme().muted_foreground)
                                        })
                                    },
                                ))
                                .child(when(
                                    move || idx == 0,
                                    || {
                                        lucide_icon(icons::FOLDER_ROOT, 12.5, move || {
                                            color(theme().muted_foreground)
                                        })
                                    },
                                ))
                                .child(when(
                                    move || idx > 0 && is_file,
                                    || {
                                        lucide_icon(icons::FILE_CODE, 12.0, move || {
                                            color(theme().foreground)
                                        })
                                    },
                                ))
                                .child(
                                    text(seg)
                                        .text_size(px(12.0))
                                        .line_height(LineHeight::Normal)
                                        .font_weight(if idx == 0 || is_file {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(move || {
                                            if idx == 0 || is_file {
                                                theme().foreground
                                            } else {
                                                theme().muted_foreground
                                            }
                                        }),
                                )
                        },
                    )),
            ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(config_chip(
                    icons::LAYERS,
                    store::selected_module_label,
                    store::cycle_selected_module,
                ))
                .child(config_chip(
                    icons::PACKAGE,
                    store::target_label,
                    store::cycle_build_target,
                ))
                .child(config_chip(
                    icons::SMARTPHONE,
                    store::device_summary,
                    store::refresh_devices,
                ))
                .child(view().w(px(1.0)).h(px(18.0)).mx_1().bg(move || theme().border))
                .child(secondary_icon_button(
                    icons::REFRESH_CW,
                    tr("toolbar.sync"),
                    store::trigger_sync,
                ))
                .child(secondary_icon_button(
                    icons::HAMMER,
                    tr("toolbar.build"),
                    store::trigger_build,
                ))
                .child(primary_icon_button(
                    icons::PLAY,
                    tr("toolbar.run"),
                    store::trigger_run,
                ))
                .child(secondary_icon_button(
                    icons::BUG,
                    tr("toolbar.debug"),
                    store::trigger_debug,
                ))
                .child(secondary_icon_button(
                    icons::CHECK_CIRCLE,
                    tr("toolbar.lint"),
                    store::trigger_lint,
                )),
        )
}

/// 主工作区横向行：左竖条 + 左项目文件树 + 中间（编辑器+底栏）+ 右辅助栏 + 右竖条。
fn main_workspace_row() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_row()
        .child(left_tool_stripe())
        .child(when(store::show_left_sidebar, left_explorer_panel))
        .child(center_column())
        .child(when(store::show_right_panel, right_auxiliary_panel))
        .child(right_tool_stripe())
}

fn left_tool_stripe() -> impl IntoElement {
    view()
        .w(px(38.0))
        .h_full()
        .py_2()
        .flex_col()
        .items_center()
        .gap_1p5()
        .bg(move || theme().sidebar)
        .border_r_1()
        .border_color(move || theme().sidebar_border)
        .child(stripe_button(
            icons::FOLDER_TREE,
            tr("tabs.project"),
            move || store::show_left_sidebar() && store::active_left_tab() == LeftToolTab::Project,
            move || store::select_left_stripe_tab(LeftToolTab::Project),
        ))
        .child(stripe_button(
            icons::PACKAGE,
            tr("tabs.resource"),
            move || store::show_left_sidebar() && store::active_left_tab() == LeftToolTab::Resource,
            move || store::select_left_stripe_tab(LeftToolTab::Resource),
        ))
        .child(stripe_button(
            icons::LIST_TREE,
            tr("tabs.structure"),
            move || store::show_left_sidebar() && store::active_left_tab() == LeftToolTab::Structure,
            move || store::select_left_stripe_tab(LeftToolTab::Structure),
        ))
}

fn left_explorer_panel() -> impl IntoElement {
    view()
        .w(px(252.0))
        .h_full()
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().sidebar)
        .border_r_1()
        .border_color(move || theme().sidebar_border)
        .child(
            view()
                .h(px(34.0))
                .px_3()
                .flex_row()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(move || theme().sidebar_border)
                .child(
                    text(move || store::active_left_tab().label())
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().sidebar_foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_0p5()
                        .child(icon_button(
                            icons::FILE_PLUS,
                            tr("explorer.new_file"),
                            || false,
                            || store::begin_new_entry(String::new(), false),
                        ))
                        .child(icon_button(
                            icons::FOLDER_PLUS,
                            tr("explorer.new_folder"),
                            || false,
                            || store::begin_new_entry(String::new(), true),
                        ))
                        .child(icon_button(
                            icons::LOCATE_FIXED,
                            tr("explorer.locate_file"),
                            || false,
                            store::locate_active_file,
                        ))
                        .child(icon_button(
                            icons::CHEVRONS_DOWN_UP,
                            tr("explorer.collapse_all"),
                            || false,
                            store::collapse_all_dirs,
                        ))
                        .child(icon_button(
                            icons::REFRESH_CW,
                            tr("explorer.refresh"),
                            || false,
                            store::refresh_workspace_tree,
                        ))
                        .child(icon_button(
                            icons::X,
                            tr("explorer.hide_panel"),
                            || false,
                            store::toggle_left_sidebar,
                        )),
                ),
        )
        .child(when(
            move || store::active_left_tab() == LeftToolTab::Project,
            project_tree_body,
        ))
        .child(when(
            move || store::active_left_tab() == LeftToolTab::Resource,
            resource_index_body,
        ))
        .child(when(
            move || store::active_left_tab() == LeftToolTab::Structure,
            structure_outline_body,
        ))
}

fn resource_index_body() -> impl IntoElement {
    scroll().flex_1().w_full().min_w(px(0.0)).min_h(px(0.0)).child(
        view()
            .w_full()
            .min_w(px(0.0))
            .p_2()
            .flex_col()
            .gap_1()
            .child(
                text(store::project_modules_summary)
                    .truncate()
                    .text_size(px(11.5))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().muted_foreground),
            )
            .child(when(
                move || store::indexed_resources().is_empty(),
                || {
                    text(tr("explorer.no_resources"))
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground)
                },
            ))
            .child(each(
                store::indexed_resources,
                |item| {
                    format!(
                        "{}:{}:{}:{}",
                        item.module_name, item.qualifier, item.kind, item.name
                    )
                },
                |item, _| {
                    let entry = item.get_untracked();
                    let expr = entry.resource_expr.clone();
                    let detail = format!("{} · {} [{}]", entry.value, entry.qualifier, entry.module_name);
                    let jump = entry.clone();
                    nsh_base::button()
                        .on_press(move || store::open_resource_entry(jump.clone()))
                        .w_full()
                        .min_w(px(0.0))
                        .px_2()
                        .py_1p5()
                        .rounded(px(4.0))
                        .flex_col()
                        .items_start()
                        .gap_0p5()
                        .hover(|s| s.bg(move || theme().sidebar_accent))
                        .child(
                            text(expr)
                                .w_full()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(12.0))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().sidebar_foreground),
                        )
                        .child(
                            text(detail)
                                .w_full()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(11.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        )
                },
            )),
    )
}

fn structure_outline_body() -> impl IntoElement {
    scroll().flex_1().w_full().min_w(px(0.0)).min_h(px(0.0)).child(
        view()
            .w_full()
            .min_w(px(0.0))
            .p_2()
            .flex_col()
            .gap_1()
            .child(when(
                move || store::outline_symbols().is_empty(),
                || {
                    text(tr("explorer.no_outline"))
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground)
                },
            ))
            .child(each(
                store::outline_symbols,
                |sym| format!("{}:{}:{}", sym.line, sym.kind, sym.name),
                |sym, _| {
                    let s = sym.get_untracked();
                    let indent = px((s.depth * 14) as f32 + 6.0);
                    view()
                        .w_full()
                        .min_w(px(0.0))
                        .h(px(24.0))
                        .pl(indent)
                        .pr_2()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .rounded(px(4.0))
                        .hover(|st| st.bg(move || theme().sidebar_accent))
                        .child(
                            text(format!("{} {}", s.kind, s.name))
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(12.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().sidebar_foreground),
                        )
                        .child(
                            text(format!(":{}", s.line))
                                .text_size(px(11.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        )
                },
            )),
    )
}

fn project_tree_body() -> impl IntoElement {
    scroll().flex_1().w_full().min_w(px(0.0)).min_h(px(0.0)).child(
        view().w_full().min_w(px(0.0)).p_1p5().flex_col().gap_0p5().child(each(
            store::visible_tree_nodes,
            |node| node.id.clone(),
            |node, _| {
                let snapshot = node.get_untracked();
                let indent = px((snapshot.depth * 14) as f32 + 6.0);
                let is_dir = snapshot.is_dir;
                let node_id = snapshot.id.clone();
                let id_for_chevron = snapshot.id.clone();
                let id_for_folder = snapshot.id.clone();
                let file_idx = snapshot.file_index;
                let lang = snapshot.language;
                let name = snapshot.name.clone();

                let selected = move || {
                    !is_dir && file_idx.is_some() && store::active_file_index() == file_idx
                };

                let file_glyph = match lang {
                    Some(LanguageId::Json5) => icons::BRACES,
                    _ => icons::FILE_CODE,
                };

                let target_dir_for_menu = if is_dir {
                    snapshot.id.to_string()
                } else {
                    snapshot
                        .parent_id
                        .as_ref()
                        .map(|p| p.to_string())
                        .unwrap_or_default()
                };
                let rel_for_delete = snapshot.id.to_string();

                let row_btn = nsh_base::button()
                    .selected(selected)
                    .on_press(move || {
                        if is_dir {
                            store::toggle_dir(node_id.clone());
                        } else if let Some(idx) = file_idx {
                            store::select_file(idx);
                        }
                    })
                    .w_full()
                    .min_w(px(0.0))
                    .h(px(26.0))
                    .pl(indent)
                    .pr_2()
                    .flex_row()
                    .items_center()
                    .justify_start()
                    .gap_1p5()
                    .rounded(px(4.0))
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
                    .child(
                        when(
                            move || is_dir,
                            move || {
                                let id_rot = id_for_chevron.clone();
                                view()
                                    .w(px(14.0))
                                    .h(px(14.0))
                                    .items_center()
                                    .justify_center()
                                    .rotate(move || {
                                        if store::is_dir_collapsed(&id_rot) {
                                            deg(0.0)
                                        } else {
                                            deg(90.0)
                                        }
                                    })
                                    .child(lucide_icon(icons::CHEVRON_RIGHT, 12.0, move || {
                                        color(theme().muted_foreground)
                                    }))
                            },
                        )
                        .otherwise(|| view().w(px(14.0)).h(px(14.0))),
                    )
                    .child(lucide_icon(
                        move || -> SharedString {
                            if is_dir {
                                if store::is_dir_collapsed(&id_for_folder) {
                                    icons::FOLDER.into()
                                } else {
                                    icons::FOLDER_OPEN.into()
                                }
                            } else {
                                file_glyph.into()
                            }
                        },
                        13.5,
                        move || {
                            if selected() {
                                color(theme().primary_foreground)
                            } else {
                                color(theme().muted_foreground)
                            }
                        },
                    ))
                    .child(
                        text(name)
                            .flex_1()
                            .min_w(px(0.0))
                            .text_left()
                            .truncate()
                            .text_size(px(12.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || {
                                if selected() {
                                    theme().primary_foreground
                                } else {
                                    theme().sidebar_foreground
                                }
                            }),
                    );

                let mut menu_items = vec![
                    context_menu_action(
                        Some(icons::FILE_PLUS),
                        tr("tree_menu.new_file"),
                        None,
                        || false,
                        {
                            let dir = target_dir_for_menu.clone();
                            move || store::begin_new_entry(dir.clone(), false)
                        },
                    )
                    .into_element(),
                    context_menu_action(
                        Some(icons::FOLDER_PLUS),
                        tr("tree_menu.new_folder"),
                        None,
                        || false,
                        move || store::begin_new_entry(target_dir_for_menu.clone(), true),
                    )
                    .into_element(),
                ];
                if let Some(idx) = file_idx {
                    menu_items.push(menu_divider().into_element());
                    menu_items.push(
                        context_menu_action(
                            Some(icons::PENCIL),
                            tr("tree_menu.rename_file"),
                            None,
                            || false,
                            move || store::begin_rename_tab(idx),
                        )
                        .into_element(),
                    );
                }
                menu_items.push(menu_divider().into_element());
                menu_items.push(
                    context_menu_action(
                        Some(icons::TRASH_2),
                        tr("tree_menu.delete"),
                        None,
                        || false,
                        move || store::begin_delete_entry(rel_for_delete.clone()),
                    )
                    .into_element(),
                );

                with_context_menu(row_btn, menu_items)
            },
        )),
    )
}

/// 中间核心区：上半部多标签代码编辑器 + 下半部底部工具面板。
fn center_column() -> impl IntoElement {
    view()
        .flex_1()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().background)
        .child(editor_pane())
        .child(when(store::show_bottom_panel, bottom_dock))
}

fn editor_pane() -> impl IntoElement {
    let tab_bar = scroll().horizontal().flex_1().min_w(px(0.0)).child(
        view().flex_row().items_center().child(each(
            store::open_tabs,
            |(idx, _)| *idx,
            |item, _| {
                let (idx, _) = item.get_untracked();
                let selected = move || store::active_file_index() == Some(idx);
                let file_glyph = match store::tab_language(idx) {
                    Some(LanguageId::Json5) => icons::BRACES,
                    _ => icons::FILE_CODE,
                };
                let tab_pill = view()
                    .relative()
                    .h(px(32.0))
                    .flex_row()
                    .items_center()
                    .gap_1p5()
                    .px_2p5()
                    .bg(move || {
                        if selected() {
                            theme().accent
                        } else {
                            theme().card
                        }
                    })
                    .border_r_1()
                    .border_color(move || theme().border)
                    .hover(|s| s.bg(move || theme().accent))
                    .child(when(
                        move || store::is_tab_pinned(idx),
                        || lucide_icon(icons::PIN, 11.0, move || color(theme().ring)),
                    ))
                    .child(lucide_icon(file_glyph, 12.5, move || {
                        if selected() {
                            color(theme().foreground)
                        } else {
                            color(theme().muted_foreground)
                        }
                    }))
                    .child(
                        nsh_base::button()
                            .on_press(move || store::select_file(idx))
                            .items_center()
                            .justify_center()
                            .child(
                                text(move || store::tab_label(idx))
                                    .text_size(px(12.5))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || {
                                        if selected() {
                                            theme().foreground
                                        } else {
                                            theme().muted_foreground
                                        }
                                    }),
                            ),
                    )
                    .child(
                        nsh_base::button()
                            .accessibility_label(tr("editor.close_tab"))
                            .on_press(move || store::close_tab(idx))
                            .w(px(16.0))
                            .h(px(16.0))
                            .items_center()
                            .justify_center()
                            .rounded(px(3.0))
                            .hover(|s| s.bg(move || theme().secondary))
                            .child(lucide_icon(icons::X, 10.5, move || {
                                color(theme().muted_foreground)
                            })),
                    )
                    .child(when(selected, || {
                        view()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .h(px(2.0))
                            .bg(move || theme().ring)
                    }));

                with_context_menu(tab_pill, tab_context_menu_items(idx))
            },
        )),
    );

    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            view()
                .h(px(32.0))
                .w_full()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .justify_between()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(tab_bar)
                .child(when(
                    move || store::active_file_index().is_some(),
                    || {
                        view()
                            .px_1p5()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(icon_button(
                                icons::COLUMNS_2,
                                tr("editor.split_right"),
                                || store::split_mode() == Some(SplitDirection::Right),
                                || {
                                    if let Some(idx) = store::active_file_index() {
                                        store::split_tab(idx, SplitDirection::Right);
                                    }
                                },
                            ))
                            .child(icon_button(
                                icons::ROWS_2,
                                tr("editor.split_down"),
                                || store::split_mode() == Some(SplitDirection::Down),
                                || {
                                    if let Some(idx) = store::active_file_index() {
                                        store::split_tab(idx, SplitDirection::Down);
                                    }
                                },
                            ))
                    },
                )),
        )
        .child(when(
            move || store::active_file_index().is_some(),
            || {
                view()
                    .flex_1()
                    .w_full()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .style_when(
                        move || store::split_mode() == Some(SplitDirection::Right),
                        |s| s.flex_row(),
                    )
                    .style_when(
                        move || store::split_mode() != Some(SplitDirection::Right),
                        |s| s.flex_col(),
                    )
                    .child(primary_editor_view())
                    .child(when(
                        move || store::split_mode().is_some(),
                        split_editor_view,
                    ))
            },
        ))
        .child(when(
            move || store::active_file_index().is_none(),
            || {
                view()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(
                        text(tr("editor.no_open_file"))
                            .text_size(px(14.0))
                            .line_height(LineHeight::Normal)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        text(tr("editor.no_open_file_hint"))
                            .text_size(px(12.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
}

fn to_editor_diagnostics(diags: Vec<open_deveco_core::Diagnostic>) -> Vec<EditorDiagnostic> {
    diags
        .into_iter()
        .map(|d| {
            let line0 = d.line.saturating_sub(1);
            let col0 = d.column.saturating_sub(1);
            let mut ed = EditorDiagnostic::default();
            ed.range = EditorRange::new(
                EditorPosition::new(line0, col0),
                EditorPosition::new(line0, col0.saturating_add(4)),
            );
            ed.severity = match d.severity {
                DiagnosticSeverity::Error => EditorDiagnosticSeverity::Error,
                DiagnosticSeverity::Warning => EditorDiagnosticSeverity::Warning,
                DiagnosticSeverity::Information => EditorDiagnosticSeverity::Info,
                DiagnosticSeverity::Hint => EditorDiagnosticSeverity::Hint,
            };
            ed.message = d.message.into();
            ed.code = d.code.map(Into::into);
            ed.source = Some("Open-DevEco LSP".into());
            ed
        })
        .collect()
}

fn to_editor_completion_kind(kind: CompletionKind) -> EditorCompletionKind {
    match kind {
        CompletionKind::Keyword => EditorCompletionKind::Keyword,
        CompletionKind::Function => EditorCompletionKind::Function,
        CompletionKind::Method => EditorCompletionKind::Method,
        CompletionKind::Class => EditorCompletionKind::Class,
        CompletionKind::Struct => EditorCompletionKind::Struct,
        CompletionKind::Interface => EditorCompletionKind::Interface,
        CompletionKind::Property => EditorCompletionKind::Property,
        CompletionKind::Variable => EditorCompletionKind::Variable,
        CompletionKind::Snippet => EditorCompletionKind::Snippet,
        CompletionKind::Text => EditorCompletionKind::Text,
    }
}

fn to_editor_decorations(breakpoints: Vec<u32>, paused_line: Option<u32>) -> Vec<EditorDecoration> {
    let mut decos = Vec::new();
    for line1 in breakpoints {
        let line0 = line1.saturating_sub(1);
        let pos = EditorPosition::new(line0, 0);
        let mut gutter = EditorGutterMark::default();
        gutter.placement = EditorGutterPlacement::Lines;
        gutter.class = Some("bg-red-500".into());

        let mut ruler = EditorOverviewRulerMark::default();
        ruler.lane = EditorOverviewRulerLane::Left;
        ruler.class = Some("bg-red-500".into());

        let mut dec = EditorDecoration::default();
        dec.range = EditorRange::new(pos, pos);
        dec.gutter = Some(gutter);
        dec.overview_ruler = Some(ruler);
        decos.push(dec);
    }
    if let Some(line1) = paused_line {
        let line0 = line1.saturating_sub(1);
        let pos = EditorPosition::new(line0, 0);
        let mut gutter = EditorGutterMark::default();
        gutter.placement = EditorGutterPlacement::Lines;
        gutter.class = Some("bg-amber-400".into());

        let mut dec = EditorDecoration::default();
        dec.range = EditorRange::new(pos, pos);
        dec.line_class = Some("bg-amber-500/20".into());
        dec.gutter = Some(gutter);
        decos.push(dec);
    }
    decos
}

fn primary_editor_view() -> impl IntoElement {
    let editor_ref = component_ref::<Editor>();
    let jump_ref = editor_ref.clone();
    let _jump_poll = set_interval(Duration::from_millis(60), move || {
        if let Some((line, col)) = store::take_pending_jump() {
            if let Some(api) = jump_ref.api::<EditorApi>() {
                api.scroll_to_line(line);
                api.set_selections(vec![EditorSelection::caret(EditorPosition::new(line, col))]);
                api.focus();
            }
        }
    });

    let comp_ref = editor_ref.clone();
    let def_ref = editor_ref.clone();

    editor()
        .component_ref(&editor_ref)
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .value(move || Some(store::active_content()))
        .language(move || Some(store::active_editor_language()))
        .diagnostics(move || to_editor_diagnostics(store::active_file_diagnostics()))
        .decorations(move || {
            to_editor_decorations(store::active_file_breakpoints(), store::active_debug_paused_line())
        })
        .completion(true)
        .completion_trigger_characters(vec![
            ".".into(),
            "@".into(),
            "$".into(),
            "\"".into(),
            ":".into(),
        ])
        .accessibility_label(tr("editor.code_editor"))
        .on_change(move |next: &SharedString| {
            store::update_active_content(next.clone());
        })
        .on_completion_request(move |req: &EditorCompletionRequest| {
            let items: Vec<EditorCompletionItem> =
                store::request_completions(req.position.line, req.position.column)
                    .into_iter()
                    .map(|item| {
                        let mut ed_item = EditorCompletionItem::new(item.label);
                        ed_item.kind = Some(to_editor_completion_kind(item.kind));
                        ed_item.detail = item.detail.map(Into::into);
                        ed_item.documentation = item.documentation.map(Into::into);
                        ed_item.insert_text = item.insert_text.map(Into::into);
                        ed_item
                    })
                    .collect();
            if let Some(api) = comp_ref.api::<EditorApi>() {
                api.present_completions(req.id, items, Some(false));
            }
        })
        .on_definition_request(move |req: &EditorDefinitionRequest| match req.trigger {
            EditorDefinitionTrigger::Hover => {
                if store::lookup_definition(req.position.line, req.position.column, false).is_some()
                {
                    if let Some(api) = def_ref.api::<EditorApi>() {
                        api.present_definition_link(req.id, req.range);
                    }
                }
            }
            EditorDefinitionTrigger::Press | EditorDefinitionTrigger::Key => {
                let _ = store::lookup_definition(req.position.line, req.position.column, true);
            }
        })
        .on_hover(move |ev: &EditorHoverEvent| {
            let first_diag = ev.diagnostics.first().map(|d| d.message.as_str());
            let _ = store::request_hover(ev.position.line, ev.position.column, first_diag);
        })
        .on_line_number_press(move |line0: &u32| {
            store::toggle_breakpoint_at_line(*line0);
        })
}

fn split_editor_view() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .style_when(
            move || store::split_mode() == Some(SplitDirection::Right),
            |s| s.border_l_1().border_color(move || theme().border),
        )
        .style_when(
            move || store::split_mode() == Some(SplitDirection::Down),
            |s| s.border_t_1().border_color(move || theme().border),
        )
        .child(
            view()
                .h(px(28.0))
                .w_full()
                .min_w(px(0.0))
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_between()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text(move || store::split_file_title())
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(12.0))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().foreground),
                )
                .child(
                    nsh_base::button()
                        .accessibility_label(tr("editor.close_split"))
                        .on_press(store::close_split)
                        .w(px(20.0))
                        .h(px(20.0))
                        .items_center()
                        .justify_center()
                        .rounded(px(3.0))
                        .hover(|s| s.bg(move || theme().accent))
                        .child(lucide_icon(icons::X, 11.0, move || {
                            color(theme().muted_foreground)
                        })),
                ),
        )
        .child(
            editor()
                .flex_1()
                .w_full()
                .h_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .value(move || Some(store::split_content()))
                .language(move || Some(store::split_editor_language()))
                .accessibility_label(tr("editor.split_code_editor"))
                .on_change(move |next: &SharedString| {
                    store::update_split_content(next.clone());
                }),
        )
}

fn tab_context_menu_items(idx: usize) -> Vec<AnyElement> {
    vec![
        context_menu_action(
            None,
            tr("tab_menu.close"),
            Some("Ctrl+F4"),
            || false,
            move || store::close_tab(idx),
        )
        .into_element(),
        context_menu_action(
            None,
            tr("tab_menu.close_others"),
            None,
            move || !store::can_close_other_tabs(idx),
            move || store::close_other_tabs(idx),
        )
        .into_element(),
        context_menu_action(
            None,
            tr("tab_menu.close_all"),
            None,
            || !store::can_close_all_tabs(),
            store::close_all_tabs,
        )
        .into_element(),
        context_menu_action(
            None,
            tr("tab_menu.close_unmodified"),
            None,
            || !store::can_close_unmodified_tabs(),
            store::close_unmodified_tabs,
        )
        .into_element(),
        menu_divider().into_element(),
        context_submenu(Some(icons::COPY), tr("tab_menu.copy_path"), [
            context_menu_action(None, tr("tab_menu.copy_abs"), None, || false, move || {
                store::copy_tab_path(idx, CopyPathKind::Absolute);
            })
            .into_element(),
            context_menu_action(None, tr("tab_menu.copy_rel"), None, || false, move || {
                store::copy_tab_path(idx, CopyPathKind::Relative);
            })
            .into_element(),
            context_menu_action(None, tr("tab_menu.copy_name"), None, || false, move || {
                store::copy_tab_path(idx, CopyPathKind::FileName);
            })
            .into_element(),
        ])
        .into_element(),
        menu_divider().into_element(),
        context_menu_action(
            Some(icons::COLUMNS_2),
            tr("tab_menu.split_right"),
            None,
            || false,
            move || store::split_tab(idx, SplitDirection::Right),
        )
        .into_element(),
        context_menu_action(
            Some(icons::ROWS_2),
            tr("tab_menu.split_down"),
            None,
            || false,
            move || store::split_tab(idx, SplitDirection::Down),
        )
        .into_element(),
        menu_divider().into_element(),
        context_menu_action(
            Some(icons::PIN),
            move || -> SharedString {
                if store::is_tab_pinned(idx) {
                    nsh_core::t!("tab_menu.unpin_tab").into()
                } else {
                    nsh_core::t!("tab_menu.pin_tab").into()
                }
            },
            None,
            || false,
            move || store::toggle_pin_tab(idx),
        )
        .into_element(),
        menu_divider().into_element(),
        context_submenu(Some(icons::FOLDER_OPEN), tr("tab_menu.open_in"), [
            context_menu_action(
                Some(icons::FOLDER_OPEN),
                tr("tab_menu.open_file_manager"),
                None,
                || false,
                move || store::open_in_file_manager(idx),
            )
            .into_element(),
            context_menu_action(
                Some(icons::FILE_TEXT),
                tr("tab_menu.open_system_app"),
                None,
                || false,
                move || store::open_in_system_app(idx),
            )
            .into_element(),
            context_menu_action(
                Some(icons::TERMINAL),
                tr("tab_menu.open_terminal"),
                None,
                || false,
                move || store::open_in_terminal(idx),
            )
            .into_element(),
        ])
        .into_element(),
        menu_divider().into_element(),
        context_submenu(Some(icons::HISTORY), tr("tab_menu.local_history"), [
            context_menu_action(
                Some(icons::HISTORY),
                tr("tab_menu.show_local_history"),
                None,
                || false,
                move || store::open_local_history_stub(idx, "show_history"),
            )
            .into_element(),
            context_menu_action(
                None,
                tr("tab_menu.put_label"),
                None,
                || false,
                move || store::open_local_history_stub(idx, "put_label"),
            )
            .into_element(),
        ])
        .into_element(),
        context_submenu(Some(icons::GIT_BRANCH), tr("tab_menu.git"), [
            context_menu_action(
                Some(icons::GIT_BRANCH),
                tr("tab_menu.git_history"),
                None,
                || false,
                move || store::open_git_stub(idx, "git_history"),
            )
            .into_element(),
            context_menu_action(
                None,
                tr("tab_menu.git_compare"),
                None,
                || false,
                move || store::open_git_stub(idx, "git_compare"),
            )
            .into_element(),
            context_menu_action(
                None,
                tr("tab_menu.git_rollback"),
                None,
                || false,
                move || store::open_git_stub(idx, "git_rollback"),
            )
            .into_element(),
        ])
        .into_element(),
        menu_divider().into_element(),
        context_menu_action(
            Some(icons::PENCIL),
            tr("tab_menu.rename_file"),
            None,
            || false,
            move || store::begin_rename_tab(idx),
        )
        .into_element(),
    ]
}

fn rename_modal() -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .z_index(100)
        .items_center()
        .justify_center()
        .bg(|| hsla(0.0, 0.0, 0.0, 0.55))
        .child(
            view()
                .w(px(390.0))
                .p_4()
                .flex_col()
                .gap_3()
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .child(
                    view()
                        .flex_col()
                        .gap_1()
                        .child(
                            text(tr("modals.rename_title"))
                                .text_size(px(14.0))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().popover_foreground),
                        )
                        .child(
                            text(store::rename_target_rel_path)
                                .truncate()
                                .text_size(px(11.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    input()
                        .w_full()
                        .h(px(32.0))
                        .px_2p5()
                        .rounded(px(4.0))
                        .bg(move || theme().background)
                        .border_1()
                        .border_color(move || theme().border)
                        .value(store::rename_draft)
                        .on_change(move |val: &str| store::set_rename_draft(val.to_owned()))
                        .placeholder(tr_string("modals.rename_placeholder"))
                        .placeholder_color(|| color(theme().muted_foreground))
                        .caret_color(|| color(theme().primary))
                        .text_size(px(13.0))
                        .text_color(move || theme().foreground),
                )
                .child(when(
                    move || store::rename_error().is_some(),
                    || {
                        text(move || store::rename_error().unwrap_or_default())
                            .text_size(px(12.0))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().destructive)
                    },
                ))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(secondary_button(tr("modals.cancel"), store::cancel_rename_tab))
                        .child(primary_button(tr("modals.ok"), store::commit_rename_tab)),
                ),
        )
}

fn new_entry_modal() -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .z_index(110)
        .items_center()
        .justify_center()
        .bg(|| hsla(0.0, 0.0, 0.0, 0.55))
        .child(
            view()
                .w(px(390.0))
                .p_4()
                .flex_col()
                .gap_3()
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .child(
                    view()
                        .flex_col()
                        .gap_1()
                        .child(
                            text(move || -> SharedString {
                                if store::new_entry_is_dir() {
                                    nsh_core::t!("modals.new_folder_title").into()
                                } else {
                                    nsh_core::t!("modals.new_file_title").into()
                                }
                            })
                            .text_size(px(14.0))
                            .line_height(LineHeight::Normal)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().popover_foreground),
                        )
                        .child(
                            text(move || {
                                format!(
                                    "{}{}",
                                    nsh_core::t!("modals.parent_dir_prefix"),
                                    store::new_entry_parent_dir()
                                )
                            })
                            .truncate()
                            .text_size(px(11.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    input()
                        .w_full()
                        .h(px(32.0))
                        .px_2p5()
                        .rounded(px(4.0))
                        .bg(move || theme().background)
                        .border_1()
                        .border_color(move || theme().border)
                        .value(store::new_entry_draft)
                        .on_change(move |val: &str| store::set_new_entry_draft(val.to_owned()))
                        .placeholder(move || {
                            if store::new_entry_is_dir() {
                                nsh_core::t!("modals.new_folder_placeholder")
                            } else {
                                nsh_core::t!("modals.new_file_placeholder")
                            }
                        })
                        .placeholder_color(|| color(theme().muted_foreground))
                        .caret_color(|| color(theme().primary))
                        .text_size(px(13.0))
                        .text_color(move || theme().foreground),
                )
                .child(when(
                    move || store::new_entry_error().is_some(),
                    || {
                        text(move || store::new_entry_error().unwrap_or_default())
                            .text_size(px(12.0))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().destructive)
                    },
                ))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(secondary_button(tr("modals.cancel"), store::cancel_new_entry))
                        .child(primary_button(tr("modals.create"), store::commit_new_entry)),
                ),
        )
}

fn delete_confirm_modal() -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .z_index(110)
        .items_center()
        .justify_center()
        .bg(|| hsla(0.0, 0.0, 0.0, 0.55))
        .child(
            view()
                .w(px(390.0))
                .p_4()
                .flex_col()
                .gap_3()
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .child(
                    text(tr("modals.delete_title"))
                        .text_size(px(14.0))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().popover_foreground),
                )
                .child(
                    text(move || {
                        format!(
                            "{}{}{}",
                            nsh_core::t!("modals.delete_confirm_prefix"),
                            store::delete_target_rel().unwrap_or_default(),
                            nsh_core::t!("modals.delete_confirm_suffix"),
                        )
                    })
                    .text_size(px(12.5))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().muted_foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(secondary_button(tr("modals.cancel"), store::cancel_delete_entry))
                        .child(primary_button(tr("modals.delete"), store::commit_delete_entry)),
                ),
        )
}

fn bottom_dock() -> impl IntoElement {
    view()
        .h(px(185.0))
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .bg(move || theme().card)
        .border_t_1()
        .border_color(move || theme().border)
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
            move || store::active_bottom_tab() == BottomTab::Debug,
            debug_panel,
        ))
        .child(when(
            move || store::active_bottom_tab() == BottomTab::Terminal,
            terminal_panel,
        ))
}

fn logs_panel() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            view()
                .h(px(28.0))
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_end()
                .gap_1p5()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(when(store::build_busy, || {
                    secondary_button(tr("panels.build_cancel"), store::cancel_active_build)
                }))
                .child(secondary_button(
                    tr("panels.build_clear"),
                    store::clear_output_logs,
                )),
        )
        .child(
            scroll().flex_1().w_full().min_h(px(0.0)).child(
                view().w_full().p_3().flex_col().gap_1().child(each(
                    move || {
                        store::output_logs()
                            .into_iter()
                            .enumerate()
                            .collect::<Vec<_>>()
                    },
                    |(idx, _)| *idx,
                    |item, _| {
                        text(move || item.get().1)
                            .text_size(px(12.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground)
                    },
                )),
            ),
        )
}

fn problems_panel() -> impl IntoElement {
    scroll().flex_1().w_full().min_h(px(0.0)).child(
        view()
            .w_full()
            .p_3()
            .flex_col()
            .gap_1()
            .child(when(
                move || store::diagnostics().is_empty(),
                || {
                    text(tr("panels.problems_empty"))
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().foreground)
                },
            ))
            .child(each(
                move || {
                    store::diagnostics()
                        .into_iter()
                        .enumerate()
                        .collect::<Vec<_>>()
                },
                |(idx, d)| format!("{}:{}:{}:{}", idx, d.file.display(), d.line, d.column),
                |item, _| {
                    let (_, diag) = item.get_untracked();
                    let sev_key = match diag.severity {
                        DiagnosticSeverity::Error => "panels.sev_err",
                        DiagnosticSeverity::Warning => "panels.sev_warn",
                        DiagnosticSeverity::Information => "panels.sev_info",
                        DiagnosticSeverity::Hint => "panels.sev_hint",
                    };
                    let is_err = diag.severity == DiagnosticSeverity::Error;
                    let is_warn = diag.severity == DiagnosticSeverity::Warning;
                    let loc_text = format!(
                        "{}:{}:{}",
                        diag.file.display(),
                        diag.line,
                        diag.column
                    );
                    let msg_text = diag.message.clone();
                    let file_jump = diag.file.clone();
                    let line_jump = diag.line;
                    let col_jump = diag.column;

                    nsh_base::button()
                        .on_press(move || {
                            store::open_diagnostic_location(
                                file_jump.clone(),
                                line_jump,
                                col_jump,
                            )
                        })
                        .w_full()
                        .min_w(px(0.0))
                        .px_2()
                        .py_1()
                        .rounded(px(4.0))
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .hover(|s| s.bg(move || theme().accent))
                        .child(
                            text(tr(sev_key))
                                .text_size(px(11.0))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || {
                                    if is_err {
                                        color(theme().destructive)
                                    } else if is_warn {
                                        hsla(0.11, 0.72, 0.62, 1.0)
                                    } else {
                                        color(theme().ring)
                                    }
                                }),
                        )
                        .child(
                            text(msg_text)
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(12.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text(loc_text)
                                .truncate()
                                .text_size(px(11.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        )
                },
            )),
    )
}

fn hilog_panel() -> impl IntoElement {
    let mut level_buttons = view().flex_row().items_center().gap_1();
    for (lvl, label_key, fixed_txt) in [
        (HiLogLevel::Debug, Some("panels.hilog_all"), ""),
        (HiLogLevel::Info, None, "I"),
        (HiLogLevel::Warn, None, "W"),
        (HiLogLevel::Error, None, "E"),
        (HiLogLevel::Fatal, None, "F"),
    ] {
        let selected = move || store::hilog_min_level() == lvl;
        level_buttons = level_buttons.child(
            nsh_base::button()
                .selected(selected)
                .on_press(move || store::set_hilog_min_level(lvl))
                .h(px(22.0))
                .px_1p5()
                .items_center()
                .justify_center()
                .rounded(px(3.0))
                .bg(move || {
                    if selected() {
                        theme().primary
                    } else {
                        theme().secondary
                    }
                })
                .hover(|s| s.bg(move || theme().accent))
                .child(
                    text(move || -> SharedString {
                        match label_key {
                            Some(k) => nsh_core::t!(k).into(),
                            None => fixed_txt.into(),
                        }
                    })
                        .text_size(px(11.0))
                        .line_height(LineHeight::Normal)
                        .text_color(move || {
                            if selected() {
                                theme().primary_foreground
                            } else {
                                theme().secondary_foreground
                            }
                        }),
                ),
        );
    }

    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            view()
                .h(px(30.0))
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(secondary_button(
                            move || -> SharedString {
                                if store::hilog_running() {
                                    nsh_core::t!("panels.hilog_stop").into()
                                } else {
                                    nsh_core::t!("panels.hilog_start").into()
                                }
                            },
                            store::toggle_hilog,
                        ))
                        .child(level_buttons)
                        .child(secondary_button(tr("panels.hilog_clear"), store::clear_hilog)),
                )
                .child(
                    input()
                        .w(px(210.0))
                        .h(px(22.0))
                        .px_2()
                        .rounded(px(3.0))
                        .bg(move || theme().background)
                        .border_1()
                        .border_color(move || theme().border)
                        .value(store::hilog_filter)
                        .on_change(move |val: &str| store::set_hilog_filter(val.to_owned()))
                        .placeholder(tr_string("panels.hilog_filter_placeholder"))
                        .placeholder_color(|| color(theme().muted_foreground))
                        .caret_color(|| color(theme().primary))
                        .text_size(px(11.5))
                        .text_color(move || theme().foreground),
                ),
        )
        .child(
            scroll().flex_1().w_full().min_h(px(0.0)).child(
                view()
                    .w_full()
                    .p_2p5()
                    .flex_col()
                    .gap_0p5()
                    .child(when(
                        move || store::filtered_hilog_entries().is_empty(),
                        || {
                            text(tr("panels.hilog_waiting"))
                                .text_size(px(12.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground)
                        },
                    ))
                    .child(each(
                        move || {
                            store::filtered_hilog_entries()
                                .into_iter()
                                .enumerate()
                                .collect::<Vec<_>>()
                        },
                        |(idx, entry)| format!("{}:{}", idx, entry.raw),
                        |item, _| {
                            let (_, entry) = item.get_untracked();
                            let lvl = entry.level;
                            let line_str = if entry.timestamp.is_empty() {
                                entry.raw
                            } else {
                                format!(
                                    "{} {} [{}] {}/{}: {}",
                                    entry.timestamp,
                                    lvl.as_char(),
                                    entry.pid,
                                    entry.domain,
                                    entry.tag,
                                    entry.message
                                )
                            };
                            text(line_str)
                                .text_size(px(11.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || match lvl {
                                    HiLogLevel::Error | HiLogLevel::Fatal => {
                                        color(theme().destructive)
                                    }
                                    HiLogLevel::Warn => hsla(0.11, 0.72, 0.62, 1.0),
                                    HiLogLevel::Info => color(theme().foreground),
                                    HiLogLevel::Debug => color(theme().muted_foreground),
                                })
                        },
                    )),
            ),
        )
}

fn debug_panel() -> impl IntoElement {
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(
            view()
                .h(px(30.0))
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(icon_button(
                            icons::PLAY,
                            tr("panels.debug_continue"),
                            || false,
                            store::debug_continue,
                        ))
                        .child(icon_button(
                            icons::PAUSE,
                            tr("panels.debug_pause"),
                            || false,
                            store::debug_pause,
                        ))
                        .child(icon_button(
                            icons::STEP_FORWARD,
                            tr("panels.debug_step_over"),
                            || false,
                            store::debug_step_over,
                        ))
                        .child(icon_button(
                            icons::ARROW_DOWN_TO_LINE,
                            tr("panels.debug_step_into"),
                            || false,
                            store::debug_step_into,
                        ))
                        .child(icon_button(
                            icons::ARROW_UP_FROM_LINE,
                            tr("panels.debug_step_out"),
                            || false,
                            store::debug_step_out,
                        ))
                        .child(icon_button(
                            icons::SQUARE,
                            tr("panels.debug_stop"),
                            || false,
                            store::debug_stop,
                        ))
                        .child(
                            text(move || -> SharedString {
                                match store::debug_snapshot() {
                                    Some(snap) => {
                                        let backend = match snap.backend {
                                            DebugBackendKind::ArktsDap => "arkts-dap",
                                            DebugBackendKind::LldbDap => "lldb-dap",
                                            DebugBackendKind::ArkCdp => "ark-cdp",
                                        };
                                        let state = match snap.status {
                                            DebugSessionStatus::Starting => "Starting".to_owned(),
                                            DebugSessionStatus::Running => "Running".to_owned(),
                                            DebugSessionStatus::Paused { reason, .. } => {
                                                format!("Paused ({reason})")
                                            }
                                            DebugSessionStatus::Stopped => "Stopped".to_owned(),
                                            DebugSessionStatus::Error(e) => format!("Error: {e}"),
                                        };
                                        format!("[{backend}] {state}").into()
                                    }
                                    None => nsh_core::t!("panels.debug_idle").into(),
                                }
                            })
                            .px_2()
                            .text_size(px(11.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(
                            input()
                                .w(px(210.0))
                                .h(px(22.0))
                                .px_2()
                                .rounded(px(3.0))
                                .bg(move || theme().background)
                                .border_1()
                                .border_color(move || theme().border)
                                .value(store::debug_eval_input)
                                .on_change(move |val: &str| store::set_debug_eval_input(val.to_owned()))
                                .placeholder(tr_string("panels.debug_eval_placeholder")),
                        )
                        .child(secondary_button(
                            tr("panels.debug_evaluate"),
                            store::debug_evaluate_expr,
                        )),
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
                    view()
                        .w(px(230.0))
                        .h_full()
                        .min_h(px(0.0))
                        .flex_col()
                        .border_r_1()
                        .border_color(move || theme().border)
                        .child(
                            text(tr("panels.debug_frames"))
                                .px_2p5()
                                .py_1()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            scroll().flex_1().w_full().min_h(px(0.0)).child(
                                view().w_full().p_1p5().flex_col().gap_0p5().child(each(
                                    move || {
                                        store::debug_snapshot()
                                            .map(|s| s.frames)
                                            .unwrap_or_default()
                                    },
                                    |f| f.id,
                                    |item, _| {
                                        let f = item.get();
                                        let label = match &f.file {
                                            Some(p) => {
                                                let name = p
                                                    .file_name()
                                                    .and_then(|n| n.to_str())
                                                    .unwrap_or("");
                                                format!("{} ({name}:{})", f.name, f.line)
                                            }
                                            None => format!("{} (: {})", f.name, f.line),
                                        };
                                        let fid = f.id;
                                        let file = f.file.clone();
                                        let line = f.line;
                                        let col = f.column;
                                        nsh_base::button()
                                            .w_full()
                                            .justify_start()
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(3.0))
                                            .hover(|s| s.bg(move || theme().accent))
                                            .on_press(move || {
                                                store::debug_select_frame(
                                                    fid,
                                                    file.clone(),
                                                    line,
                                                    col,
                                                );
                                            })
                                            .child(
                                                text(label)
                                                    .truncate()
                                                    .text_size(px(11.5))
                                                    .line_height(LineHeight::Normal)
                                                    .text_color(move || theme().foreground),
                                            )
                                    },
                                )),
                            ),
                        ),
                )
                .child(
                    view()
                        .w(px(260.0))
                        .h_full()
                        .min_h(px(0.0))
                        .flex_col()
                        .border_r_1()
                        .border_color(move || theme().border)
                        .child(
                            text(tr("panels.debug_variables"))
                                .px_2p5()
                                .py_1()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            scroll().flex_1().w_full().min_h(px(0.0)).child(
                                view()
                                    .w_full()
                                    .p_2()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(when(
                                        move || store::debug_eval_result().is_some(),
                                        || {
                                            text(move || {
                                                store::debug_eval_result().unwrap_or_default()
                                            })
                                            .text_size(px(11.5))
                                            .line_height(LineHeight::Normal)
                                            .text_color(hsla(0.38, 0.65, 0.55, 1.0))
                                        },
                                    ))
                                    .child(each(
                                        move || {
                                            store::debug_snapshot()
                                                .map(|s| s.variables)
                                                .unwrap_or_default()
                                        },
                                        |v| v.name.clone(),
                                        |item, _| {
                                            let v = item.get();
                                            let row = match &v.var_type {
                                                Some(ty) => format!("{} ({ty}) = {}", v.name, v.value),
                                                None => format!("{} = {}", v.name, v.value),
                                            };
                                            text(row)
                                                .text_size(px(11.5))
                                                .line_height(LineHeight::Normal)
                                                .text_color(move || theme().foreground)
                                        },
                                    ))
                                    .child(each(
                                        store::all_breakpoints,
                                        |bp| format!("{}:{}", bp.file.display(), bp.line),
                                        |item, _| {
                                            let bp = item.get();
                                            let name = bp
                                                .file
                                                .file_name()
                                                .and_then(|n| n.to_str())
                                                .unwrap_or("file")
                                                .to_owned();
                                            let label = format!("● {name}:{}", bp.line);
                                            let path = bp.file.clone();
                                            let line = bp.line;
                                            nsh_base::button()
                                                .w_full()
                                                .justify_start()
                                                .px_1()
                                                .py_0p5()
                                                .rounded(px(3.0))
                                                .hover(|s| s.bg(move || theme().accent))
                                                .on_press(move || {
                                                    store::open_diagnostic_location(
                                                        path.clone(),
                                                        line,
                                                        1,
                                                    );
                                                })
                                                .child(
                                                    text(label)
                                                        .text_size(px(11.5))
                                                        .line_height(LineHeight::Normal)
                                                        .text_color(hsla(0.0, 0.72, 0.60, 1.0)),
                                                )
                                        },
                                    )),
                            ),
                        ),
                )
                .child(
                    view()
                        .flex_1()
                        .h_full()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .flex_col()
                        .child(
                            text(tr("panels.debug_console"))
                                .px_2p5()
                                .py_1()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            scroll().flex_1().w_full().min_h(px(0.0)).child(
                                view().w_full().p_2().flex_col().gap_0p5().child(each(
                                    move || {
                                        store::debug_console_logs()
                                            .into_iter()
                                            .enumerate()
                                            .collect::<Vec<_>>()
                                    },
                                    |(idx, _)| *idx,
                                    |item, _| {
                                        text(move || item.get().1)
                                            .text_size(px(11.5))
                                            .line_height(LineHeight::Normal)
                                            .text_color(move || theme().muted_foreground)
                                    },
                                )),
                            ),
                        ),
                ),
        )
}

fn terminal_panel() -> impl IntoElement {
    let term_ref = component_ref::<Terminal>();
    let _ = store::ensure_terminal_session(80, 24);
    let _pump = set_interval(Duration::from_millis(24), move || {
        let bytes = store::drain_terminal_output();
        if !bytes.is_empty() {
            if let Some(api) = term_ref.api::<TerminalApi>() {
                api.write_bytes(&bytes);
            }
        }
    });

    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().background)
        .child(
            view()
                .h(px(26.0))
                .px_2p5()
                .flex_row()
                .items_center()
                .justify_between()
                .bg(move || theme().card)
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text(store::terminal_status)
                        .truncate()
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                )
                .child(icon_button(
                    icons::REFRESH_CW,
                    tr("explorer.restart_terminal"),
                    || false,
                    move || {
                        if let Some(api) = term_ref.api::<TerminalApi>() {
                            api.reset();
                        }
                        store::restart_terminal_session();
                    },
                )),
        )
        .child(
            terminal()
                .component_ref(&term_ref)
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .px_2()
                .py_1()
                .font_size(px(12.5))
                .line_height(px(17.5))
                .cursor_style(|s| s.w(px(2.0)).bg(move || theme().primary))
                .accessibility_label(tr("tabs.terminal"))
                .on_data(move |data: &SharedString| {
                    store::write_terminal_input(data.as_bytes());
                })
                .on_resize(move |ev: &TerminalEvent| {
                    if let TerminalEvent::Resize(cols, rows) = *ev {
                        store::resize_terminal(cols as u16, rows as u16);
                    }
                }),
        )
}

/// 右侧辅助栏（Previewer / Inspector / Profiler / Device）。
fn right_auxiliary_panel() -> impl IntoElement {
    view()
        .w(px(330.0))
        .h_full()
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().card)
        .border_l_1()
        .border_color(move || theme().border)
        .child(
            view()
                .h(px(34.0))
                .px_3()
                .flex_row()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text(move || store::active_right_tab().label())
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground),
                )
                .child(icon_button(
                    icons::X,
                    tr("explorer.hide_right_panel"),
                    || false,
                    store::toggle_right_panel,
                )),
        )
        .child(
            scroll()
                .flex_1()
                .w_full()
                .min_h(px(0.0))
                .child(
                    view()
                        .w_full()
                        .p_3()
                        .flex_col()
                        .child(when(
                            move || store::active_right_tab() == RightPanelTab::Previewer,
                            previewer_body,
                        ))
                        .child(when(
                            move || store::active_right_tab() == RightPanelTab::Inspector,
                            inspector_body,
                        ))
                        .child(when(
                            move || store::active_right_tab() == RightPanelTab::Profiler,
                            profiler_body,
                        ))
                        .child(when(
                            move || store::active_right_tab() == RightPanelTab::Device,
                            device_body,
                        ))
                        .child(when(
                            move || store::active_right_tab() == RightPanelTab::Ohpm,
                            ohpm_body,
                        )),
                ),
        )
}

fn previewer_body() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(
            text(tr("panels.preview_title"))
                .text_size(px(13.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            text(store::preview_state_label)
                .text_size(px(12.0))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
        .child(
            view()
                .w_full()
                .h(px(340.0))
                .p_3()
                .rounded(px(18.0))
                .border_2()
                .border_color(move || theme().border)
                .bg(move || theme().background)
                .flex_col()
                .child(
                    view()
                        .h(px(20.0))
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            text("14:50")
                                .text_size(px(11.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        )
                        .child(
                            text("HarmonyOS")
                                .text_size(px(11.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(
                            text("Hello Open-DevEco")
                                .text_size(px(15.0))
                                .line_height(LineHeight::Normal)
                                .font_weight(FontWeight::BOLD),
                        )
                        .child(
                            text(tr("panels.preview_stub_subtitle"))
                                .text_size(px(12.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
        .child(secondary_icon_button(
            icons::PLAY,
            tr("panels.start_preview"),
            store::trigger_preview,
        ))
}

fn inspector_body() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            text(tr("panels.inspector_title"))
                .text_size(px(13.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            text(tr("panels.inspector_desc"))
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
}

fn profiler_body() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(
            text(tr("panels.profiler_title"))
                .text_size(px(13.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            text(tr("panels.profiler_desc"))
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
        .child(secondary_icon_button(
            icons::ACTIVITY,
            tr("panels.capture_cpu"),
            store::trigger_profiler,
        ))
}

fn device_body() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(
            text(tr("panels.device_title"))
                .text_size(px(13.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            text(store::device_summary)
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(secondary_icon_button(
                    icons::REFRESH_CW,
                    tr("panels.refresh_devices"),
                    store::refresh_devices,
                ))
                .child(secondary_icon_button(
                    icons::ACTIVITY,
                    move || -> SharedString {
                        if store::hilog_running() {
                            nsh_core::t!("panels.hilog_stop").into()
                        } else {
                            nsh_core::t!("panels.hilog_start").into()
                        }
                    },
                    store::toggle_hilog,
                )),
        )
        .child(when(
            move || store::devices().is_empty(),
            || {
                text(tr("panels.device_none"))
                    .text_size(px(12.0))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(each(
            store::devices,
            |d| d.id.clone(),
            |item, _| {
                let dev = item.get_untracked();
                let id_match = dev.id.clone();
                let id_press = dev.id.clone();
                let state_key = match dev.state {
                    DeviceState::Online => "panels.device_online",
                    DeviceState::Offline => "panels.device_offline",
                    DeviceState::Unauthorized => "panels.device_unauthorized",
                };
                let dev_id_display = dev.id.clone();
                let selected = move || {
                    store::selected_device_id().as_deref() == Some(id_match.as_str())
                };
                let sel_prop = selected.clone();
                let sel_bg = selected.clone();
                let sel_hover = selected.clone();
                let sel_fg1 = selected.clone();
                let sel_fg2 = selected;
                nsh_base::button()
                    .selected(sel_prop)
                    .on_press(move || store::select_device(id_press.clone()))
                    .w_full()
                    .min_w(px(0.0))
                    .p_2()
                    .rounded(px(4.0))
                    .bg(move || {
                        if sel_bg() {
                            theme().primary
                        } else {
                            theme().background
                        }
                    })
                    .border_1()
                    .border_color(move || theme().border)
                    .hover(|s| {
                        s.bg(move || {
                            if sel_hover() {
                                theme().primary
                            } else {
                                theme().accent
                            }
                        })
                    })
                    .flex_col()
                    .items_start()
                    .gap_0p5()
                    .child(
                        text(dev.name.clone())
                            .w_full()
                            .truncate()
                            .text_size(px(12.5))
                            .line_height(LineHeight::Normal)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || {
                                if sel_fg1() {
                                    theme().primary_foreground
                                } else {
                                    theme().foreground
                                }
                            }),
                    )
                    .child(
                        text(move || {
                            format!("{} · {}", dev_id_display, nsh_core::t!(state_key))
                        })
                            .w_full()
                            .truncate()
                            .text_size(px(11.0))
                            .line_height(LineHeight::Normal)
                            .text_color(move || {
                                if sel_fg2() {
                                    theme().primary_foreground
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                    )
            },
        ))
}

fn ohpm_subtab_button(
    label: impl IntoReactive<SharedString>,
    tab: OhpmTab,
) -> impl IntoElement {
    nsh_base::button()
        .selected(move || store::ohpm_tab() == tab)
        .on_press(move || store::set_ohpm_tab(tab))
        .flex_1()
        .h(px(26.0))
        .px_2()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .bg(move || {
            if store::ohpm_tab() == tab {
                theme().primary
            } else {
                theme().secondary
            }
        })
        .border_1()
        .border_color(move || theme().border)
        .hover(|s| {
            s.bg(move || {
                if store::ohpm_tab() == tab {
                    theme().primary
                } else {
                    theme().accent
                }
            })
        })
        .child(
            text(label)
                .truncate()
                .text_size(px(12.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if store::ohpm_tab() == tab {
                        theme().primary_foreground
                    } else {
                        theme().foreground
                    }
                }),
        )
}

fn ohpm_body() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_2p5()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(ohpm_subtab_button(tr("panels.ohpm_online"), OhpmTab::Online))
                .child(ohpm_subtab_button(
                    tr("panels.ohpm_installed"),
                    OhpmTab::Installed,
                ))
                .child(icon_button(
                    icons::REFRESH_CW,
                    tr("panels.ohpm_refresh"),
                    || false,
                    store::refresh_ohpm_modules,
                )),
        )
        .child(when(
            move || !store::ohpm_modules().is_empty(),
            || {
                secondary_button(
                    move || -> SharedString {
                        store::ohpm_active_module()
                            .map(|m| {
                                format!(
                                    "{} ({})",
                                    m.module_name,
                                    m.dependencies.len()
                                )
                            })
                            .unwrap_or_else(|| nsh_core::t!("panels.ohpm_no_modules"))
                            .into()
                    },
                    store::cycle_ohpm_module,
                )
            },
        ))
        .child(when(
            move || store::ohpm_notice().is_some(),
            || {
                view()
                    .w_full()
                    .p_2()
                    .rounded(px(4.0))
                    .bg(move || theme().muted)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text(move || store::ohpm_notice().unwrap_or_default())
                            .w_full()
                            .text_size(px(11.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().foreground),
                    )
            },
        ))
        .child(when(
            move || store::ohpm_tab() == OhpmTab::Online,
            ohpm_online_view,
        ))
        .child(when(
            move || store::ohpm_tab() == OhpmTab::Installed,
            ohpm_installed_view,
        ))
}

fn ohpm_online_view() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(
                    input()
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(26.0))
                        .px_2()
                        .rounded(px(4.0))
                        .bg(move || theme().background)
                        .border_1()
                        .border_color(move || theme().border)
                        .value(store::ohpm_search_query)
                        .on_change(move |val: &str| store::set_ohpm_search_query(val.to_owned()))
                        .placeholder(tr_string("panels.ohpm_search_placeholder")),
                )
                .child(primary_button(tr("panels.ohpm_search_btn"), move || {
                    store::ohpm_search(false);
                })),
        )
        .child(
            view()
                .w_full()
                .flex_col()
                .gap_1p5()
                .child(
                    nsh_base::button()
                        .selected(store::ohpm_use_custom_host)
                        .on_press(store::toggle_ohpm_custom_host)
                        .h(px(24.0))
                        .px_2()
                        .flex_row()
                        .items_center()
                        .justify_start()
                        .gap_1p5()
                        .rounded(px(4.0))
                        .bg(move || {
                            if store::ohpm_use_custom_host() {
                                theme().accent
                            } else {
                                theme().background
                            }
                        })
                        .border_1()
                        .border_color(move || theme().border)
                        .child(
                            text(move || {
                                let marker = if store::ohpm_use_custom_host() {
                                    "[x]"
                                } else {
                                    "[ ]"
                                };
                                format!("{} {}", marker, nsh_core::t!("panels.ohpm_custom_host"))
                            })
                                .text_size(px(11.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().foreground),
                        ),
                )
                .child(when(store::ohpm_use_custom_host, || {
                    input()
                        .w_full()
                        .h(px(26.0))
                        .px_2()
                        .rounded(px(4.0))
                        .bg(move || theme().background)
                        .border_1()
                        .border_color(move || theme().border)
                        .value(store::ohpm_custom_host)
                        .on_change(move |val: &str| store::set_ohpm_custom_host(val.to_owned()))
                        .placeholder(tr_string("panels.ohpm_host_placeholder"))
                })),
        )
        .child(when(
            move || store::ohpm_results().is_empty() && !store::ohpm_busy(),
            || {
                text(tr("panels.ohpm_empty_results"))
                    .text_size(px(12.0))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(each(
            store::ohpm_results,
            |p| format!("{}@{}", p.name, p.latest_version),
            |item, _| {
                let pkg = item.get_untracked();
                let pkg_name = pkg.name.clone();
                let pkg_ver = pkg.latest_version.clone();
                let pkg_id = pkg.id.clone();

                let name_for_badge = pkg_name.clone();
                let ver_for_badge = pkg_ver.clone();
                let name_for_view = pkg_name.clone();
                let name_for_install = pkg_name.clone();
                let ver_for_install = pkg_ver.clone();
                let name_for_update = pkg_name.clone();
                let ver_for_update = pkg_ver.clone();
                let name_for_remove = pkg_name.clone();

                let check_not_installed = pkg_name.clone();
                let check_needs_update = pkg_name.clone();
                let ver_needs_update = pkg_ver.clone();
                let check_is_installed = pkg_name.clone();

                let meta = match (pkg.author_name.is_empty(), pkg.license.is_empty()) {
                    (false, false) => format!("{} · {}", pkg.author_name, pkg.license),
                    (false, true) => pkg.author_name.clone(),
                    (true, false) => pkg.license.clone(),
                    (true, true) => String::new(),
                };
                let keywords = if pkg.keywords.is_empty() {
                    String::new()
                } else {
                    pkg.keywords.join(" · ")
                };

                view()
                    .w_full()
                    .p_2()
                    .rounded(px(4.0))
                    .bg(move || theme().background)
                    .border_1()
                    .border_color(move || theme().border)
                    .flex_col()
                    .gap_1()
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(
                                text(pkg_name.clone())
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(12.5))
                                    .line_height(LineHeight::Normal)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                text(move || {
                                    if let Some(inst) = store::ohpm_installed_version_for(&name_for_badge) {
                                        format!("{} -> {}", inst, ver_for_badge)
                                    } else {
                                        format!("v{}", ver_for_badge)
                                    }
                                })
                                    .text_size(px(11.0))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().muted_foreground),
                            ),
                    )
                    .child(when(
                        {
                            let has_meta = !meta.is_empty();
                            move || has_meta
                        },
                        {
                            let meta_text = meta.clone();
                            move || {
                                text(meta_text.clone())
                                    .w_full()
                                    .truncate()
                                    .text_size(px(11.0))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().muted_foreground)
                            }
                        },
                    ))
                    .child(when(
                        {
                            let has_desc = !pkg.description.is_empty();
                            move || has_desc
                        },
                        {
                            let desc = pkg.description.clone();
                            move || {
                                text(desc.clone())
                                    .w_full()
                                    .text_size(px(11.5))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().foreground)
                            }
                        },
                    ))
                    .child(when(
                        {
                            let has_keywords = !keywords.is_empty();
                            move || has_keywords
                        },
                        {
                            let kw = keywords.clone();
                            move || {
                                text(kw.clone())
                                    .w_full()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().muted_foreground)
                            }
                        },
                    ))
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .child(secondary_button(tr("panels.ohpm_view"), move || {
                                store::ohpm_open_detail_url(name_for_view.clone(), pkg_id.clone());
                            }))
                            .child(when(
                                move || store::ohpm_installed_version_for(&check_not_installed).is_none(),
                                {
                                    let n = name_for_install.clone();
                                    let v = ver_for_install.clone();
                                    move || {
                                        let n2 = n.clone();
                                        let v2 = v.clone();
                                        primary_button(tr("panels.ohpm_install"), move || {
                                            store::ohpm_install_or_update(n2.clone(), v2.clone());
                                        })
                                    }
                                },
                            ))
                            .child(when(
                                move || {
                                    store::ohpm_installed_version_for(&check_needs_update)
                                        .is_some_and(|v| v.trim_start_matches('^') != ver_needs_update)
                                },
                                {
                                    let n = name_for_update.clone();
                                    let v = ver_for_update.clone();
                                    move || {
                                        let n2 = n.clone();
                                        let v2 = v.clone();
                                        primary_button(tr("panels.ohpm_update"), move || {
                                            store::ohpm_install_or_update(n2.clone(), v2.clone());
                                        })
                                    }
                                },
                            ))
                            .child(when(
                                move || store::ohpm_installed_version_for(&check_is_installed).is_some(),
                                {
                                    let n = name_for_remove.clone();
                                    move || {
                                        let n2 = n.clone();
                                        secondary_button(tr("panels.ohpm_remove"), move || {
                                            store::ohpm_remove_dependency(n2.clone());
                                        })
                                    }
                                },
                            )),
                    )
            },
        ))
        .child(when(
            move || !store::ohpm_results().is_empty(),
            || {
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        text(store::ohpm_page_summary)
                            .text_size(px(11.0))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(when(store::ohpm_can_next_page, || {
                        secondary_button(tr("panels.ohpm_next_page"), move || {
                            store::ohpm_search(true);
                        })
                    }))
            },
        ))
}

fn ohpm_installed_view() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(when(
            move || store::ohpm_active_module().is_none(),
            || {
                text(tr("panels.ohpm_no_modules"))
                    .text_size(px(12.0))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().muted_foreground)
            },
        ))
        .child(when(
            move || store::ohpm_active_module().is_some(),
            || {
                view()
                    .w_full()
                    .flex_col()
                    .gap_2()
                    .child(
                        view()
                            .w_full()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .child(
                                text(move || {
                                    store::ohpm_active_module()
                                        .map(|m| m.oh_package_path.display().to_string())
                                        .unwrap_or_default()
                                })
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(11.0))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().muted_foreground),
                            )
                            .child(primary_button(
                                tr("panels.ohpm_run_install"),
                                store::ohpm_run_install_active,
                            )),
                    )
                    .child(when(
                        move || {
                            store::ohpm_active_module()
                                .map(|m| m.dependencies.is_empty())
                                .unwrap_or(true)
                        },
                        || {
                            text(tr("panels.ohpm_no_deps"))
                                .text_size(px(12.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground)
                        },
                    ))
                    .child(each(
                        move || {
                            store::ohpm_active_module()
                                .map(|m| m.dependencies)
                                .unwrap_or_default()
                        },
                        |(name, ver)| format!("{}@{}", name, ver),
                        |item, _| {
                            let (dep_name, dep_ver) = item.get_untracked();
                            let name_for_remove = dep_name.clone();
                            view()
                                .w_full()
                                .p_2()
                                .rounded(px(4.0))
                                .bg(move || theme().background)
                                .border_1()
                                .border_color(move || theme().border)
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_1p5()
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            text(dep_name.clone())
                                                .w_full()
                                                .truncate()
                                                .text_size(px(12.0))
                                                .line_height(LineHeight::Normal)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().foreground),
                                        )
                                        .child(
                                            text(dep_ver.clone())
                                                .w_full()
                                                .truncate()
                                                .text_size(px(11.0))
                                                .line_height(LineHeight::Normal)
                                                .text_color(move || theme().muted_foreground),
                                        ),
                                )
                                .child(secondary_button(tr("panels.ohpm_remove"), move || {
                                    store::ohpm_remove_dependency(name_for_remove.clone());
                                }))
                        },
                    ))
            },
        ))
}

fn right_tool_stripe() -> impl IntoElement {
    view()
        .w(px(38.0))
        .h_full()
        .py_2()
        .flex_col()
        .items_center()
        .gap_1p5()
        .bg(move || theme().sidebar)
        .border_l_1()
        .border_color(move || theme().sidebar_border)
        .child(stripe_button(
            icons::SMARTPHONE,
            tr("tabs.previewer"),
            move || store::show_right_panel() && store::active_right_tab() == RightPanelTab::Previewer,
            move || store::select_right_stripe_tab(RightPanelTab::Previewer),
        ))
        .child(stripe_button(
            icons::LAYERS,
            tr("tabs.inspector"),
            move || store::show_right_panel() && store::active_right_tab() == RightPanelTab::Inspector,
            move || store::select_right_stripe_tab(RightPanelTab::Inspector),
        ))
        .child(stripe_button(
            icons::ACTIVITY,
            tr("tabs.profiler"),
            move || store::show_right_panel() && store::active_right_tab() == RightPanelTab::Profiler,
            move || store::select_right_stripe_tab(RightPanelTab::Profiler),
        ))
        .child(stripe_button(
            icons::CPU,
            tr("tabs.device"),
            move || store::show_right_panel() && store::active_right_tab() == RightPanelTab::Device,
            move || store::select_right_stripe_tab(RightPanelTab::Device),
        ))
        .child(stripe_button(
            icons::PACKAGE,
            tr("tabs.ohpm"),
            move || store::show_right_panel() && store::active_right_tab() == RightPanelTab::Ohpm,
            move || store::select_right_stripe_tab(RightPanelTab::Ohpm),
        ))
}

/// 底部工具窗口切换条（DevEco 4.1 经典带图标与文字名称切换条，点击激活/再次点击关闭）。
fn bottom_tool_window_bar() -> impl IntoElement {
    view()
        .h(px(26.0))
        .w_full()
        .min_w(px(0.0))
        .px_2()
        .flex_row()
        .items_center()
        .gap_1()
        .bg(move || theme().sidebar)
        .border_t_1()
        .border_color(move || theme().border)
        .child(bottom_stripe_button(
            icons::HAMMER,
            tr("tabs.build"),
            move || store::show_bottom_panel() && store::active_bottom_tab() == BottomTab::BuildOutput,
            move || store::select_bottom_stripe_tab(BottomTab::BuildOutput),
        ))
        .child(bottom_stripe_button(
            icons::CHECK_CIRCLE,
            tr("tabs.problems"),
            move || store::show_bottom_panel() && store::active_bottom_tab() == BottomTab::Problems,
            move || store::select_bottom_stripe_tab(BottomTab::Problems),
        ))
        .child(bottom_stripe_button(
            icons::ACTIVITY,
            tr("tabs.hilog"),
            move || store::show_bottom_panel() && store::active_bottom_tab() == BottomTab::HiLog,
            move || store::select_bottom_stripe_tab(BottomTab::HiLog),
        ))
        .child(bottom_stripe_button(
            icons::BUG,
            tr("tabs.debug"),
            move || store::show_bottom_panel() && store::active_bottom_tab() == BottomTab::Debug,
            move || store::select_bottom_stripe_tab(BottomTab::Debug),
        ))
        .child(bottom_stripe_button(
            icons::TERMINAL,
            tr("tabs.terminal"),
            move || store::show_bottom_panel() && store::active_bottom_tab() == BottomTab::Terminal,
            move || store::select_bottom_stripe_tab(BottomTab::Terminal),
        ))
}

/// 最底部状态栏：显示后台任务状态、语言快速切换与文件编码/行尾/协议。
fn status_bar() -> impl IntoElement {
    view()
        .h(px(24.0))
        .w_full()
        .min_w(px(0.0))
        .px_2p5()
        .flex_row()
        .items_center()
        .justify_between()
        .bg(move || theme().muted)
        .border_t_1()
        .border_color(move || theme().border)
        .child(
            text(store::status_message)
                .truncate()
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .child(top_menu(
                    move || SharedString::from(store::ui_language().native_name()),
                    LanguageOption::ALL
                        .into_iter()
                        .map(|lang| {
                            menu_action(lang.native_name(), move || {
                                store::set_ui_language(lang);
                            })
                            .into_element()
                        })
                        .collect(),
                ))
                .child(
                    text(store::active_language_label)
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    text("UTF-8")
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    text("LF")
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                )
                .child(
                    text("GPL-3.0")
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                ),
        )
}
