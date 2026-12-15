//! 经典 DevEco Studio 三栏工作区布局：
//! 顶部功能菜单栏 + 配置与运行调试工具栏；
//! 中部：左竖向工具条 + 左侧项目文件树 + 中间编辑器/底部工具面板 + 右侧辅助栏 + 右竖向工具条；
//! 底部：工具窗口快捷切换与全局状态栏。

use std::time::Duration;

use nsh_base::{Terminal, TerminalApi, TerminalEvent, editor, input, terminal, theme, title_bar};
use nsh_core::LineHeight;
use nsh_core::element::{ImageSrc, KeyOptions};
use nsh_core::keymap::When;
use nsh_core::prelude::*;
use open_deveco_core::LanguageId;

use crate::controls::{
    bottom_stripe_button, config_chip, context_menu_action, context_submenu, icon_button,
    lucide_icon, menu_action, menu_divider, primary_button, primary_icon_button,
    secondary_button, secondary_icon_button, stripe_button, top_menu, with_context_menu,
};
use crate::icons;
use crate::store::{
    self, BottomTab, CopyPathKind, LeftToolTab, RightPanelTab, SplitDirection,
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
    let _watch_poll = set_interval(Duration::from_millis(500), store::poll_workspace_fs_changes);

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
                    "文件",
                    vec![
                        menu_action("打开项目...", store::open_project_dialog),
                        menu_action("新建项目...", store::create_project_stub),
                        menu_action("保存当前文件", store::save_active_file),
                        menu_action("返回欢迎页", store::back_to_welcome),
                    ],
                ))
                .child(top_menu(
                    "视图",
                    vec![
                        menu_action("切换项目文件树", store::toggle_left_sidebar),
                        menu_action("切换右侧辅助栏", store::toggle_right_panel),
                        menu_action("切换底部工具栏", store::toggle_bottom_panel),
                    ],
                ))
                .child(top_menu(
                    "代码",
                    vec![menu_action("代码检查 (Lint)", store::trigger_lint)],
                ))
                .child(top_menu(
                    "构建",
                    vec![
                        menu_action("同步工程 (Sync Hvigor)", store::trigger_sync),
                        menu_action("构建当前目标", store::trigger_build),
                        menu_action("切换产物类型 (HAP/HSP/APP)", store::cycle_build_target),
                    ],
                ))
                .child(top_menu(
                    "运行",
                    vec![
                        menu_action("运行 'entry'", store::trigger_run),
                        menu_action("调试 'entry'", store::trigger_debug),
                    ],
                ))
                .child(top_menu(
                    "工具",
                    vec![
                        menu_action("SDK 与工具链设置...", store::open_settings_modal),
                        menu_action("刷新设备列表 (HDC)", store::refresh_devices),
                        menu_action("打开 Previewer", store::trigger_preview),
                        menu_action("打开 Profiler", store::trigger_profiler),
                    ],
                ))
                .child(top_menu(
                    "帮助",
                    vec![menu_action("返回欢迎页 / 学习", store::back_to_welcome)],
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
                    "Sync",
                    store::trigger_sync,
                ))
                .child(secondary_icon_button(
                    icons::HAMMER,
                    "Build",
                    store::trigger_build,
                ))
                .child(primary_icon_button(
                    icons::PLAY,
                    "Run",
                    store::trigger_run,
                ))
                .child(secondary_icon_button(
                    icons::BUG,
                    "Debug",
                    store::trigger_debug,
                ))
                .child(secondary_icon_button(
                    icons::CHECK_CIRCLE,
                    "Lint",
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
            "Project",
            move || store::show_left_sidebar() && store::active_left_tab() == LeftToolTab::Project,
            move || store::select_left_stripe_tab(LeftToolTab::Project),
        ))
        .child(stripe_button(
            icons::PACKAGE,
            "Resource ($r)",
            move || store::show_left_sidebar() && store::active_left_tab() == LeftToolTab::Resource,
            move || store::select_left_stripe_tab(LeftToolTab::Resource),
        ))
        .child(stripe_button(
            icons::LIST_TREE,
            "Structure",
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
                            "新建文件",
                            || false,
                            || store::begin_new_entry(String::new(), false),
                        ))
                        .child(icon_button(
                            icons::FOLDER_PLUS,
                            "新建文件夹",
                            || false,
                            || store::begin_new_entry(String::new(), true),
                        ))
                        .child(icon_button(
                            icons::LOCATE_FIXED,
                            "定位当前文件",
                            || false,
                            store::locate_active_file,
                        ))
                        .child(icon_button(
                            icons::CHEVRONS_DOWN_UP,
                            "全部折叠",
                            || false,
                            store::collapse_all_dirs,
                        ))
                        .child(icon_button(
                            icons::REFRESH_CW,
                            "刷新目录",
                            || false,
                            store::refresh_workspace_tree,
                        ))
                        .child(icon_button(
                            icons::X,
                            "收起左侧面板",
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
                    text("当前工程未索引到 resources/ 资源项")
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
                    text("当前文件暂无可识别结构符号")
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
                        "新建文件…",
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
                        "新建文件夹…",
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
                            "重命名文件…",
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
                        "删除…",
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
                            .accessibility_label("关闭标签")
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
                                "向右拆分",
                                || store::split_mode() == Some(SplitDirection::Right),
                                || {
                                    if let Some(idx) = store::active_file_index() {
                                        store::split_tab(idx, SplitDirection::Right);
                                    }
                                },
                            ))
                            .child(icon_button(
                                icons::ROWS_2,
                                "向下拆分",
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
                        text("未打开文件")
                            .text_size(px(14.0))
                            .line_height(LineHeight::Normal)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(
                        text("从左侧项目文件列表选择 .ets 或 .json5 文件开始编辑")
                            .text_size(px(12.5))
                            .line_height(LineHeight::Normal)
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
}

fn primary_editor_view() -> impl IntoElement {
    editor()
        .flex_1()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .value(move || Some(store::active_content()))
        .language(move || Some(store::active_editor_language()))
        .accessibility_label("Code Editor")
        .on_change(move |next: &SharedString| {
            store::update_active_content(next.clone());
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
                        .accessibility_label("关闭拆分视图")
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
                .accessibility_label("Split Code Editor")
                .on_change(move |next: &SharedString| {
                    store::update_split_content(next.clone());
                }),
        )
}

fn tab_context_menu_items(idx: usize) -> Vec<AnyElement> {
    vec![
        context_menu_action(
            None,
            "关闭(C)",
            Some("Ctrl+F4"),
            || false,
            move || store::close_tab(idx),
        )
        .into_element(),
        context_menu_action(
            None,
            "关闭其他标签页(O)",
            None,
            move || !store::can_close_other_tabs(idx),
            move || store::close_other_tabs(idx),
        )
        .into_element(),
        context_menu_action(
            None,
            "关闭所有标签页(A)",
            None,
            || !store::can_close_all_tabs(),
            store::close_all_tabs,
        )
        .into_element(),
        context_menu_action(
            None,
            "关闭未修改标签页(U)",
            None,
            || !store::can_close_unmodified_tabs(),
            store::close_unmodified_tabs,
        )
        .into_element(),
        menu_divider().into_element(),
        context_submenu(Some(icons::COPY), "复制路径/引用…", [
            context_menu_action(None, "绝对路径", None, || false, move || {
                store::copy_tab_path(idx, CopyPathKind::Absolute);
            })
            .into_element(),
            context_menu_action(None, "相对路径", None, || false, move || {
                store::copy_tab_path(idx, CopyPathKind::Relative);
            })
            .into_element(),
            context_menu_action(None, "文件名", None, || false, move || {
                store::copy_tab_path(idx, CopyPathKind::FileName);
            })
            .into_element(),
        ])
        .into_element(),
        menu_divider().into_element(),
        context_menu_action(
            Some(icons::COLUMNS_2),
            "向右拆分",
            None,
            || false,
            move || store::split_tab(idx, SplitDirection::Right),
        )
        .into_element(),
        context_menu_action(
            Some(icons::ROWS_2),
            "向下拆分",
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
                    "取消固定标签页(I)".into()
                } else {
                    "固定标签页(I)".into()
                }
            },
            None,
            || false,
            move || store::toggle_pin_tab(idx),
        )
        .into_element(),
        menu_divider().into_element(),
        context_submenu(Some(icons::FOLDER_OPEN), "打开于", [
            context_menu_action(
                Some(icons::FOLDER_OPEN),
                "在文件管理器中显示",
                None,
                || false,
                move || store::open_in_file_manager(idx),
            )
            .into_element(),
            context_menu_action(
                Some(icons::FILE_TEXT),
                "在系统默认应用中打开",
                None,
                || false,
                move || store::open_in_system_app(idx),
            )
            .into_element(),
            context_menu_action(
                Some(icons::TERMINAL),
                "在内置终端中定位",
                None,
                || false,
                move || store::open_in_terminal(idx),
            )
            .into_element(),
        ])
        .into_element(),
        menu_divider().into_element(),
        context_submenu(Some(icons::HISTORY), "本地历史记录(H)", [
            context_menu_action(
                Some(icons::HISTORY),
                "显示本地历史记录… (预留)",
                None,
                || false,
                move || store::open_local_history_stub(idx, "显示历史"),
            )
            .into_element(),
            context_menu_action(
                None,
                "放入标签… (预留)",
                None,
                || false,
                move || store::open_local_history_stub(idx, "放入标签"),
            )
            .into_element(),
        ])
        .into_element(),
        context_submenu(Some(icons::GIT_BRANCH), "Git(G)", [
            context_menu_action(
                Some(icons::GIT_BRANCH),
                "显示历史记录 (预留)",
                None,
                || false,
                move || store::open_git_stub(idx, "显示历史记录"),
            )
            .into_element(),
            context_menu_action(
                None,
                "比较当前版本 (预留)",
                None,
                || false,
                move || store::open_git_stub(idx, "比较当前版本"),
            )
            .into_element(),
            context_menu_action(
                None,
                "回滚… (预留)",
                None,
                || false,
                move || store::open_git_stub(idx, "回滚"),
            )
            .into_element(),
        ])
        .into_element(),
        menu_divider().into_element(),
        context_menu_action(
            Some(icons::PENCIL),
            "重命名文件…",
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
                            text("重命名文件")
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
                        .placeholder("输入新文件名")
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
                        .child(secondary_button("取消", store::cancel_rename_tab))
                        .child(primary_button("确定", store::commit_rename_tab)),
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
                            text(move || {
                                if store::new_entry_is_dir() {
                                    "新建文件夹"
                                } else {
                                    "新建文件"
                                }
                            })
                            .text_size(px(14.0))
                            .line_height(LineHeight::Normal)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().popover_foreground),
                        )
                        .child(
                            text(move || format!("父目录: {}", store::new_entry_parent_dir()))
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
                                "例如 components"
                            } else {
                                "例如 Helper.ets"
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
                        .child(secondary_button("取消", store::cancel_new_entry))
                        .child(primary_button("创建", store::commit_new_entry)),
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
                    text("确认删除")
                        .text_size(px(14.0))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().popover_foreground),
                )
                .child(
                    text(move || {
                        format!(
                            "确定从磁盘永久删除 {} ？",
                            store::delete_target_rel().unwrap_or_default()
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
                        .child(secondary_button("取消", store::cancel_delete_entry))
                        .child(primary_button("删除", store::commit_delete_entry)),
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
            move || store::active_bottom_tab() == BottomTab::Terminal,
            terminal_panel,
        ))
}

fn logs_panel() -> impl IntoElement {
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
    )
}

fn problems_panel() -> impl IntoElement {
    scroll().flex_1().w_full().min_h(px(0.0)).child(
        view().w_full().p_3().child(when(
            move || store::diagnostics().is_empty(),
            || {
                text("No problems detected in active workspace.")
                    .text_size(px(12.5))
                    .line_height(LineHeight::Normal)
                    .text_color(move || theme().foreground)
            },
        )),
    )
}

fn hilog_panel() -> impl IntoElement {
    scroll().flex_1().w_full().min_h(px(0.0)).child(
        view().w_full().p_3().child(
            text("HiLog stream waiting for connected HarmonyOS / OpenHarmony device...")
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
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
                    "重启终端会话",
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
                .accessibility_label("Integrated Terminal")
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
        .w(px(300.0))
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
                    "收起右侧辅助栏",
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
            text("ArkUI Previewer (PLACEHOLDER-02)")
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
                            text("Preview Canvas Stub")
                                .text_size(px(12.0))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
        .child(secondary_icon_button(
            icons::PLAY,
            "Start Preview",
            store::trigger_preview,
        ))
}

fn inspector_body() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            text("ArkUI Component Tree (PLACEHOLDER-07)")
                .text_size(px(13.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            text("参考 hdckit / uitest dumpLayout 获取真机布局树后在此渲染组件属性与盒模型。")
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
            text("Profiler (PLACEHOLDER-07)")
                .text_size(px(13.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            text("CPU / Heap / HiTrace 采样管道占位，后续对接 arkts-dap 与 NSH Canvas 火焰图。")
                .text_size(px(12.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().muted_foreground),
        )
        .child(secondary_icon_button(
            icons::ACTIVITY,
            "Capture CPU",
            store::trigger_profiler,
        ))
}

fn device_body() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_3()
        .child(
            text("Device Manager (HDC)")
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
        .child(secondary_icon_button(
            icons::REFRESH_CW,
            "刷新设备",
            store::refresh_devices,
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
            "Previewer",
            move || store::show_right_panel() && store::active_right_tab() == RightPanelTab::Previewer,
            move || store::select_right_stripe_tab(RightPanelTab::Previewer),
        ))
        .child(stripe_button(
            icons::LAYERS,
            "Inspector",
            move || store::show_right_panel() && store::active_right_tab() == RightPanelTab::Inspector,
            move || store::select_right_stripe_tab(RightPanelTab::Inspector),
        ))
        .child(stripe_button(
            icons::ACTIVITY,
            "Profiler",
            move || store::show_right_panel() && store::active_right_tab() == RightPanelTab::Profiler,
            move || store::select_right_stripe_tab(RightPanelTab::Profiler),
        ))
        .child(stripe_button(
            icons::CPU,
            "Device",
            move || store::show_right_panel() && store::active_right_tab() == RightPanelTab::Device,
            move || store::select_right_stripe_tab(RightPanelTab::Device),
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
            "Build",
            move || store::show_bottom_panel() && store::active_bottom_tab() == BottomTab::BuildOutput,
            move || store::select_bottom_stripe_tab(BottomTab::BuildOutput),
        ))
        .child(bottom_stripe_button(
            icons::CHECK_CIRCLE,
            "Problems",
            move || store::show_bottom_panel() && store::active_bottom_tab() == BottomTab::Problems,
            move || store::select_bottom_stripe_tab(BottomTab::Problems),
        ))
        .child(bottom_stripe_button(
            icons::ACTIVITY,
            "HiLog",
            move || store::show_bottom_panel() && store::active_bottom_tab() == BottomTab::HiLog,
            move || store::select_bottom_stripe_tab(BottomTab::HiLog),
        ))
        .child(bottom_stripe_button(
            icons::TERMINAL,
            "Terminal",
            move || store::show_bottom_panel() && store::active_bottom_tab() == BottomTab::Terminal,
            move || store::select_bottom_stripe_tab(BottomTab::Terminal),
        ))
}

/// 最底部状态栏：显示后台任务状态与文件语言/编码/行尾/协议。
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
