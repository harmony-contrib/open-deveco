//! DevEco 风格工作区布局壳层：
//! 顶部功能菜单栏 + 配置与运行调试工具栏；
//! 两侧工具条之间是三栏编辑区和共用的全宽停靠面板，底部保留全局状态栏。

use std::time::Duration;

use nsh_base::{h_resizable, resizable_panel, theme, title_bar, v_resizable};
use nsh_core::element::KeyOptions;
use nsh_core::keymap::When;
use nsh_core::prelude::*;
use nsh_core::{EllipsizeMode, LineHeight};
use open_deveco_core::LogRecordLevel;

use crate::controls::{
    app_icon, config_chip, config_menu, context_submenu, icon_button, lucide_icon, menu_action,
    menu_divider, primary_icon_button, secondary_icon_button, stripe_button, top_menu,
};
use crate::editor::editor_pane;
use crate::i18n::{LanguageOption, tr};
use crate::icons::Lucide;
use crate::modals::{
    code_actions_modal, delete_confirm_modal, local_history_modal, new_entry_modal, rename_modal,
    rename_symbol_modal, workspace_symbol_modal,
};
use crate::panels::{
    debug_panel, hilog_panel, inspector_body, left_explorer_panel, logs_panel, previewer_body,
    problems_panel, profiler_body, references_panel, terminal_panel,
};
use crate::store::{self, BottomTab, LeftToolTab, RightPanelTab};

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
    if nsh_core::desktop::Shortcut::parse("shift+f12", apple).is_ok() {
        nsh_core::element::on_key_with("shift+f12", always, |_| store::find_references_at_cursor());
    }
    if nsh_core::desktop::Shortcut::parse("f2", apple).is_ok() {
        nsh_core::element::on_key_with("f2", always, |_| store::begin_rename_symbol_at_cursor());
    }
    if nsh_core::desktop::Shortcut::parse("ctrl+shift+o", apple).is_ok() {
        nsh_core::element::on_key_with("ctrl+shift+o", always, |_| {
            store::open_workspace_symbol_modal()
        });
    }
    if nsh_core::desktop::Shortcut::parse("mod+shift+f", apple).is_ok() {
        nsh_core::element::on_key_with("mod+shift+f", always, |_| {
            if !store::show_left_sidebar() || store::active_left_tab() != LeftToolTab::Search {
                store::select_left_stripe_tab(LeftToolTab::Search);
            }
        });
    }
    if nsh_core::desktop::Shortcut::parse("mod+9", apple).is_ok() {
        nsh_core::element::on_key_with("mod+9", always, |_| crate::plugins::vcs::graph::toggle());
    }
    if nsh_core::desktop::Shortcut::parse("mod+k", apple).is_ok() {
        nsh_core::element::on_key_with("mod+k", always, |_| crate::plugins::vcs::open());
    }
    nsh_core::element::on_key_with("alt+f12", always, |_| {
        store::select_bottom_stripe_tab(BottomTab::Terminal);
    });
    store::git::watch();
    crate::plugins::bind_shortcuts();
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
        .child(work_area())
        .child(status_bar())
        .child(when(move || store::rename_target().is_some(), rename_modal))
        .child(when(store::show_new_entry_modal, new_entry_modal))
        .child(when(
            move || store::delete_target_rel().is_some(),
            delete_confirm_modal,
        ))
        .child(when(store::show_rename_symbol_modal, rename_symbol_modal))
        .child(when(store::show_code_actions_modal, code_actions_modal))
        .child(when(
            store::show_workspace_symbol_modal,
            workspace_symbol_modal,
        ))
        .child(when(
            store::refactor::visible,
            crate::modals::refactor_dialog,
        ))
        .child(local_history_modal())
        .child(when(crate::plugins::vcs::merge::listing, || {
            dynamic(crate::plugins::vcs::merge::conflicts)
        }))
        .child(when(
            move || store::hover_tooltip().is_some(),
            hover_tooltip_popup,
        ))
}

fn hover_tooltip_popup() -> impl IntoElement {
    view()
        .absolute()
        .z_index(200)
        .left(move || Length::from(px(store::hover_tooltip().map(|t| t.x).unwrap_or(0.0))))
        .top(move || Length::from(px(store::hover_tooltip().map(|t| t.y).unwrap_or(0.0))))
        .max_w(px(460.0))
        .p_2p5()
        .rounded(move || theme().radius)
        .bg(move || theme().popover)
        .border_1()
        .border_color(move || theme().border)
        .shadow_lg()
        .pointer_events(PointerEvents::None)
        .child(
            text(move || store::hover_tooltip().map(|t| t.text).unwrap_or_default())
                .text_size(px(11.5))
                .line_height(LineHeight::Normal)
                .text_color(move || theme().popover_foreground),
        )
}

/// 顶部第一行：集成窗口标题与功能菜单栏（支持拖拽移动与双击最大化）。
fn menu_bar_row() -> impl IntoElement {
    title_bar()
        .h(px(34.0))
        .w_full()
        .min_w(px(0.0))
        .justify_between()
        .bg(move || theme().sidebar)
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            view()
                .px_2p5()
                .flex_row()
                .items_center()
                .gap_1()
                .child(app_icon(18.0))
                .child(top_menu(
                    tr("menu.file"),
                    vec![
                        menu_action(tr("menu.open_project"), store::open_project_dialog)
                            .into_element(),
                        menu_action(tr("vcs.attach"), store::attach_folders).into_element(),
                        menu_action(tr("menu.new_project"), store::create_project_stub)
                            .into_element(),
                        menu_action(tr("menu.save_file"), store::save_active_file).into_element(),
                        menu_divider().into_element(),
                        menu_action(tr("menu.settings"), store::open_preferences).into_element(),
                        menu_action(tr("menu.back_welcome"), store::back_to_welcome).into_element(),
                        crate::plugins::main_menu("menu.file"),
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
                        crate::plugins::main_menu("menu.view"),
                    ],
                ))
                .child(top_menu(
                    tr("menu.code"),
                    vec![
                        menu_action(tr("menu.code_lint"), store::trigger_lint).into_element(),
                        menu_action(tr("menu.code_format"), store::format_active_file)
                            .into_element(),
                        menu_divider().into_element(),
                        menu_action(tr("menu.find_references"), store::find_references_at_cursor)
                            .into_element(),
                        menu_action(
                            tr("menu.rename_symbol"),
                            store::begin_rename_symbol_at_cursor,
                        )
                        .into_element(),
                        when(store::refactor::available, || {
                            menu_action(tr("refactor.open"), store::refactor::open)
                        })
                        .into_element(),
                        when(store::can_undo_plugin_workspace_edit, || {
                            menu_action(tr("plugin_tools.undo"), || {
                                store::undo_plugin_workspace_edit();
                            })
                        })
                        .into_element(),
                        when(store::can_redo_plugin_workspace_edit, || {
                            menu_action(tr("refactor.redo"), || {
                                store::redo_plugin_workspace_edit();
                            })
                        })
                        .into_element(),
                        menu_action(
                            tr("menu.show_code_actions"),
                            store::request_code_actions_at_cursor,
                        )
                        .into_element(),
                        menu_action(
                            tr("menu.workspace_symbol"),
                            store::open_workspace_symbol_modal,
                        )
                        .into_element(),
                        crate::plugins::main_menu("menu.code"),
                    ],
                ))
                .child(top_menu(
                    tr("menu.build"),
                    vec![
                        menu_action(tr("menu.sync_project"), store::trigger_sync).into_element(),
                        menu_action(tr("menu.build_target"), store::trigger_build).into_element(),
                        menu_action(tr("menu.cycle_target"), store::cycle_build_target)
                            .into_element(),
                        crate::plugins::main_menu("menu.build"),
                    ],
                ))
                .child(top_menu(
                    tr("menu.run"),
                    vec![
                        menu_action(tr("menu.run_entry"), store::trigger_run).into_element(),
                        menu_action(tr("menu.debug_entry"), store::trigger_debug).into_element(),
                        crate::plugins::main_menu("menu.run"),
                        crate::plugins::native_tools(true),
                    ],
                ))
                .child(top_menu(
                    tr("menu.tools"),
                    vec![
                        menu_action(tr("plugins.title"), crate::plugins::open_manager)
                            .into_element(),
                        menu_action(tr("plugins.commands"), crate::plugins::open_palette)
                            .into_element(),
                        menu_action(tr("vcs.commit_tab"), crate::plugins::vcs::open).into_element(),
                        menu_action(tr("vcs.open"), || crate::plugins::vcs::graph::open(None))
                            .into_element(),
                        crate::plugins::tool_windows(),
                        menu_divider().into_element(),
                        menu_action(tr("menu.sdk_settings"), store::open_toolchain_settings)
                            .into_element(),
                        menu_action(tr("menu.open_device_manager"), store::open_device_window)
                            .into_element(),
                        menu_action(tr("menu.open_ohpm"), store::open_ohpm_window).into_element(),
                        menu_action(tr("menu.refresh_devices"), store::refresh_devices)
                            .into_element(),
                        menu_action(tr("menu.open_previewer"), store::trigger_preview)
                            .into_element(),
                        menu_action(tr("menu.open_profiler"), store::trigger_profiler)
                            .into_element(),
                        menu_divider().into_element(),
                        context_submenu(
                            Some(Lucide::SlidersHorizontal),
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
                            Some(Lucide::FileText),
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
                        crate::plugins::main_menu("menu.tools"),
                        crate::plugins::native_tools(false),
                    ],
                ))
                .child(top_menu(
                    tr("menu.help"),
                    vec![
                        menu_action(tr("menu.welcome_learn"), store::back_to_welcome)
                            .into_element(),
                        crate::plugins::main_menu("menu.help"),
                    ],
                )),
        )
}

/// 紧凑窗口保留主操作的文字，其余动作通过图标和提示显示。
fn toolbar_action(
    compact: Signal<bool>,
    icon: Lucide,
    key: &'static str,
    on_press: fn(),
) -> impl IntoElement {
    when(
        move || compact.get(),
        move || {
            nsh_base::button()
                .accessibility_label(tr(key))
                .tooltip(nsh_base::tooltip().child(text(tr(key))))
                .on_press(on_press)
                .w(px(30.0))
                .h(px(28.0))
                .items_center()
                .justify_center()
                .rounded(move || theme().radius)
                .hover(|s| s.bg(move || theme().accent))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(lucide_icon(icon, 15.0, || color(theme().foreground)))
        },
    )
    .otherwise(move || secondary_icon_button(icon, tr(key), on_press))
}

/// 路径中段可省略，始终为当前文件保留空间。
fn breadcrumbs() -> impl IntoElement {
    let path = computed(store::breadcrumb_segments);
    let capacity = signal(3_usize);
    view()
        .on_layout(move |bounds: &Bounds<Points>| {
            // 每段预留约 64 px，收起中间目录时保留项目名、省略图标和文件名。
            capacity.set(((bounds.size.width.0 / 64.0) as usize).max(3));
        })
        .tooltip(nsh_base::tooltip().child(text(move || {
            path.with(|parts| {
                parts
                    .iter()
                    .map(|(name, _)| name.as_str())
                    .collect::<Vec<_>>()
                    .join("/")
            })
        })))
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .flex_row()
        .items_center()
        .gap_1p5()
        .child(lucide_icon(Lucide::FolderRoot, 14.0, || {
            color(theme().ring)
        }))
        .child(dynamic(move || {
            let mut parts = path.get();
            let hidden = parts.len().saturating_sub(capacity.get());
            if hidden > 0 {
                parts.drain(2..2 + hidden);
            }
            let mut row = view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_1p5();
            for (i, (name, is_file)) in parts.into_iter().enumerate() {
                if i > 0 {
                    row = row.child(lucide_icon(Lucide::ChevronRight, 12.0, || {
                        color(theme().muted_foreground)
                    }));
                }
                if i == 1 && hidden > 0 {
                    row = row.child(lucide_icon(Lucide::Ellipsis, 14.0, || {
                        color(theme().muted_foreground)
                    }));
                    continue;
                }
                let label = text(name)
                    .min_w(px(0.0))
                    .number_of_lines(1u32)
                    .text_overflow(EllipsizeMode::Middle)
                    .text_size(px(12.5))
                    .line_height(LineHeight::Normal);
                row = row.child(if is_file {
                    label
                        .flex_shrink_0()
                        .max_w(relative(0.55))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(|| theme().foreground)
                } else {
                    label
                        .flex_shrink(1.0)
                        .text_color(|| theme().muted_foreground)
                });
            }
            row
        }))
}

/// 顶部第二行：导航面包屑、运行配置与构建调试操作。
fn run_toolbar() -> impl IntoElement {
    let compact = signal(false);
    view()
        .on_layout(move |bounds: &Bounds<Points>| compact.set(bounds.size.width < px(1060.0)))
        .h(px(42.0))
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
        .child(breadcrumbs())
        .child(
            view()
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .gap_1p5()
                .child(crate::plugins::command_menu("toolbar"))
                .child(module_config_menu())
                .child(config_chip(
                    Lucide::Smartphone,
                    store::device_summary,
                    store::open_device_window,
                ))
                .child(
                    view()
                        .w(px(1.0))
                        .h(px(18.0))
                        .mx_1()
                        .bg(move || theme().border),
                )
                .child(toolbar_action(
                    compact,
                    Lucide::RefreshCw,
                    "toolbar.sync",
                    store::trigger_sync,
                ))
                .child(toolbar_action(
                    compact,
                    Lucide::Hammer,
                    "toolbar.build",
                    store::trigger_build,
                ))
                .child(primary_icon_button(
                    Lucide::Play,
                    tr("toolbar.run"),
                    store::trigger_run,
                ))
                .child(toolbar_action(
                    compact,
                    Lucide::Bug,
                    "toolbar.debug",
                    store::trigger_debug,
                ))
                .child(toolbar_action(
                    compact,
                    Lucide::CircleCheckBig,
                    "toolbar.lint",
                    store::trigger_lint,
                )),
        )
}

fn module_config_menu() -> impl IntoElement {
    let mut items: Vec<AnyElement> = store::module_choices()
        .into_iter()
        .map(|choice| {
            let label = choice.clone();
            menu_action(choice, move || store::select_module_choice(label.clone())).into_element()
        })
        .collect();
    items.push(menu_divider().into_element());
    items.push(
        menu_action(
            tr("menu.edit_configurations"),
            store::edit_run_configuration_stub,
        )
        .into_element(),
    );
    config_menu(Lucide::Layers, store::selected_module_label, items)
}

/// An open tool stays selected when another pane has keyboard focus.
fn tool_focus() -> (ElementRef, Signal<bool>) {
    let panel = element_ref();
    let focused = signal(false);
    panel.on_focus_in(move || focused.set(true));
    panel.on_focus_out(move || focused.set(false));
    (panel, focused)
}

/// Both side rails remain reachable at every dock height.
fn work_area() -> impl IntoElement {
    let (left, left_focus) = tool_focus();
    let (right, right_focus) = tool_focus();
    let (dock, dock_focus) = tool_focus();
    view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex_row()
        .child(left_tool_stripe(left_focus, dock_focus))
        .child(
            view().flex_1().h_full().min_w(px(0.)).child(
                v_resizable()
                    .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                    .child(
                        resizable_panel()
                            .visible(|| !store::bottom_panel_maximized())
                            .min_size(px(165.))
                            .child(main_workspace_row(left, right)),
                    )
                    .child(
                        resizable_panel()
                            .fixed(|| !store::bottom_panel_maximized())
                            .visible(store::show_bottom_panel)
                            .size(px(232.))
                            .min_size(px(140.))
                            .child(bottom_dock().element_ref(&dock)),
                    ),
            ),
        )
        .child(right_tool_stripe(right_focus))
}

/// Project, editor and preview share the space above the tool window.
fn main_workspace_row(left: ElementRef, right: ElementRef) -> impl IntoElement {
    // 两侧固定面板的常规宽度加上编辑器最小宽度为 812pt，另留两条分隔线。
    let constrained = signal(false);
    let compact =
        move || constrained.get() && store::show_left_sidebar() && store::show_right_panel();
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_row()
        .child(
            view()
                .flex_1()
                .h_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .on_layout(move |bounds: &Bounds<Points>| {
                    constrained.set(bounds.size.width < px(814.0));
                })
                .child(
                    h_resizable()
                        .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                        .child(
                            resizable_panel()
                                .visible(store::show_left_sidebar)
                                .fixed(true)
                                .size(px(252.0))
                                .min_size(px(210.0))
                                .max_size(move || Some(px(if compact() { 224.0 } else { 480.0 })))
                                .child(left_explorer_panel().element_ref(&left)),
                        )
                        .child(
                            resizable_panel().min_size(px(260.0)).child(
                                when(crate::plugins::vcs::has_detail, crate::plugins::vcs::detail)
                                    .otherwise(editor_pane),
                            ),
                        )
                        .child(
                            resizable_panel()
                                .visible(store::show_right_panel)
                                .fixed(true)
                                .size(px(300.0))
                                .min_size(px(220.0))
                                .max_size(move || Some(px(if compact() { 268.0 } else { 560.0 })))
                                .child(right_auxiliary_panel().element_ref(&right)),
                        ),
                ),
        )
}

fn left_tool_stripe(focused: Signal<bool>, dock: Signal<bool>) -> impl IntoElement {
    view()
        .w(px(40.0))
        .h_full()
        .py_1()
        .flex_col()
        .items_center()
        .gap_0p5()
        .bg(move || theme().sidebar)
        .border_r_1()
        .border_color(move || theme().sidebar_border)
        .child(stripe_button(
            focused,
            Lucide::Folder,
            tr("tabs.project"),
            move || store::show_left_sidebar() && store::active_left_tab() == LeftToolTab::Project,
            move || store::select_left_stripe_tab(LeftToolTab::Project),
        ))
        .child(when(crate::plugins::vcs::commit_available, move || {
            stripe_button(
                focused,
                Lucide::GitCommitHorizontal,
                tr("vcs.commit_tab"),
                move || store::show_left_sidebar() && store::active_left_tab() == LeftToolTab::Git,
                crate::plugins::vcs::toggle,
            )
        }))
        .child(stripe_button(
            focused,
            Lucide::Package,
            tr("tabs.resource"),
            move || store::show_left_sidebar() && store::active_left_tab() == LeftToolTab::Resource,
            move || store::select_left_stripe_tab(LeftToolTab::Resource),
        ))
        .child(stripe_button(
            focused,
            Lucide::ListTree,
            tr("tabs.structure"),
            move || {
                store::show_left_sidebar() && store::active_left_tab() == LeftToolTab::Structure
            },
            move || store::select_left_stripe_tab(LeftToolTab::Structure),
        ))
        .child(stripe_button(
            focused,
            Lucide::Search,
            tr("tabs.search"),
            move || store::show_left_sidebar() && store::active_left_tab() == LeftToolTab::Search,
            move || store::select_left_stripe_tab(LeftToolTab::Search),
        ))
        .child(view().flex_1().min_h(px(0.)))
        .child(when(store::has_report, move || {
            dock_button(dock, Lucide::ListChecks, BottomTab::Reports)
        }))
        .child(dock_button(dock, Lucide::SearchCode, BottomTab::References))
        .child(dock_button(dock, Lucide::Bug, BottomTab::Debug))
        .child(dock_button(dock, Lucide::Hammer, BottomTab::BuildOutput))
        .child(dock_button(dock, Lucide::ScrollText, BottomTab::HiLog))
        .child(dock_button(
            dock,
            Lucide::SquareTerminal,
            BottomTab::Terminal,
        ))
        .child(dock_button(
            dock,
            Lucide::CircleExclamationPoint,
            BottomTab::Problems,
        ))
        .child(stripe_button(
            dock,
            Lucide::GitBranch,
            move || {
                SharedString::from(nsh_core::t!(if store::git::selected().is_some() {
                    "vcs.git"
                } else {
                    "vcs.open"
                }))
            },
            crate::plugins::vcs::graph::visible,
            crate::plugins::vcs::graph::toggle,
        ))
}

fn dock_button(focused: Signal<bool>, icon: Lucide, tab: BottomTab) -> impl IntoElement {
    stripe_button(
        focused,
        icon,
        tr(tab.i18n_key()),
        move || store::show_bottom_panel() && store::active_bottom_tab() == tab,
        move || store::select_bottom_stripe_tab(tab),
    )
}

fn bottom_dock() -> View {
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().card)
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
        // Keep each live Ghostty grid mounted when another tool takes the dock.
        .child(terminal_panel())
        .child(when(
            crate::plugins::vcs::graph::visible,
            crate::plugins::vcs::graph::panel,
        ))
        .child(when(
            move || store::active_bottom_tab() == BottomTab::References,
            references_panel,
        ))
        .child(when(
            move || store::active_bottom_tab() == BottomTab::Reports,
            store::report_panel,
        ))
}

/// 右侧辅助栏（Previewer / Inspector / Profiler）。
fn right_auxiliary_panel() -> View {
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().card)
        .child(
            view()
                .h(px(40.0))
                .flex_shrink_0()
                .bg(|| theme().sidebar)
                .px_3()
                .flex_row()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    text(move || store::active_right_tab().label())
                        .text_size(px(13.0))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::BOLD)
                        .text_color(move || theme().foreground),
                )
                .child(icon_button(
                    Lucide::Minus,
                    tr("explorer.hide_right_panel"),
                    || false,
                    store::toggle_right_panel,
                )),
        )
        .child(
            scroll().flex_1().w_full().min_h(px(0.0)).child(
                view()
                    .w_full()
                    .p_3()
                    .flex_col()
                    .child(when(
                        || {
                            store::show_right_panel()
                                && store::active_right_tab() == RightPanelTab::Previewer
                        },
                        previewer_body,
                    ))
                    .child(when(
                        move || store::active_right_tab() == RightPanelTab::Inspector,
                        inspector_body,
                    ))
                    .child(when(
                        move || store::active_right_tab() == RightPanelTab::Profiler,
                        profiler_body,
                    )),
            ),
        )
}

fn right_tool_stripe(focused: Signal<bool>) -> impl IntoElement {
    view()
        .w(px(40.0))
        .h_full()
        .py_1()
        .flex_col()
        .items_center()
        .gap_0p5()
        .bg(move || theme().sidebar)
        .border_l_1()
        .border_color(move || theme().sidebar_border)
        .child(stripe_button(
            focused,
            Lucide::Smartphone,
            tr("tabs.previewer"),
            move || {
                store::show_right_panel() && store::active_right_tab() == RightPanelTab::Previewer
            },
            move || store::select_right_stripe_tab(RightPanelTab::Previewer),
        ))
        .child(stripe_button(
            focused,
            Lucide::Layers,
            tr("tabs.inspector"),
            move || {
                store::show_right_panel() && store::active_right_tab() == RightPanelTab::Inspector
            },
            move || store::select_right_stripe_tab(RightPanelTab::Inspector),
        ))
        .child(stripe_button(
            focused,
            Lucide::Activity,
            tr("tabs.profiler"),
            move || {
                store::show_right_panel() && store::active_right_tab() == RightPanelTab::Profiler
            },
            move || store::select_right_stripe_tab(RightPanelTab::Profiler),
        ))
        .child(
            view()
                .w(px(20.0))
                .h(px(1.0))
                .my_1()
                .bg(move || theme().border),
        )
        .child(stripe_button(
            focused,
            Lucide::Cpu,
            tr("tabs.device"),
            store::show_device_window,
            store::toggle_device_window,
        ))
        .child(stripe_button(
            focused,
            Lucide::Package,
            tr("tabs.ohpm"),
            store::show_ohpm_window,
            store::toggle_ohpm_window,
        ))
}

/// 最底部状态栏：显示 Git 分支、问题诊断计数、后台任务状态、光标行列、语言快速切换与文件编码/行尾/协议。
fn status_bar() -> impl IntoElement {
    view()
        .h(px(26.0))
        .w_full()
        .min_w(px(0.0))
        .px_2p5()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .bg(move || theme().muted)
        .border_t_1()
        .border_color(move || theme().border)
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap_2p5()
                .child(when(
                    move || store::git_branch().is_some(),
                    crate::plugins::vcs::branch_menu,
                ))
                .child(when(store::git::annotated, || {
                    text(store::git::annotation)
                        .max_w(px(270.))
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground)
                }))
                .child(
                    nsh_base::button()
                        .accessibility_label(tr("tabs.problems"))
                        .on_press(|| store::select_bottom_stripe_tab(BottomTab::Problems))
                        .h(px(18.0))
                        .px_1p5()
                        .flex_shrink_0()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .rounded(px(3.0))
                        .hover(|s| s.bg(move || theme().accent))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_0p5()
                                .child(lucide_icon(Lucide::CircleX, 11.5, move || {
                                    let (errs, _) = store::diagnostics_counts();
                                    if errs > 0 {
                                        color(theme().destructive)
                                    } else {
                                        color(theme().muted_foreground)
                                    }
                                }))
                                .child(
                                    text(move || store::diagnostics_counts().0.to_string())
                                        .text_size(px(11.5))
                                        .line_height(LineHeight::Normal)
                                        .text_color(move || {
                                            let (errs, _) = store::diagnostics_counts();
                                            if errs > 0 {
                                                color(theme().destructive)
                                            } else {
                                                color(theme().muted_foreground)
                                            }
                                        }),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_0p5()
                                .child(lucide_icon(
                                    Lucide::TriangleExclamationPoint,
                                    11.5,
                                    move || {
                                        let (_, warns) = store::diagnostics_counts();
                                        if warns > 0 {
                                            color(crate::theme::WARNING)
                                        } else {
                                            color(theme().muted_foreground)
                                        }
                                    },
                                ))
                                .child(
                                    text(move || store::diagnostics_counts().1.to_string())
                                        .text_size(px(11.5))
                                        .line_height(LineHeight::Normal)
                                        .text_color(move || {
                                            let (_, warns) = store::diagnostics_counts();
                                            if warns > 0 {
                                                color(crate::theme::WARNING)
                                            } else {
                                                color(theme().muted_foreground)
                                            }
                                        }),
                                ),
                        ),
                )
                .child(crate::plugins::command_menu("statusBar"))
                .child(
                    text(store::status_message)
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .child(
            view()
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .gap_3()
                .child(when(
                    move || store::active_file_index().is_some(),
                    || {
                        text(move || {
                            let (line, col) = store::editor_cursor_pos();
                            format!("Ln {line}, Col {col}")
                        })
                        .text_size(px(11.5))
                        .line_height(LineHeight::Normal)
                        .text_color(move || theme().muted_foreground)
                    },
                ))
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

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::platform::Os;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;

    #[component]
    fn SettingsHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        view()
            .w_full()
            .flex_col()
            .child(menu_bar_row())
            .child(crate::windows::settings_window())
    }

    #[test]
    fn file_menu_opens_one_searchable_settings_dialog() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SettingsHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1060.0), px(720.0));
        let mut app = Headless::start(config).expect("start settings");
        app.wait_for("文件")?;
        app.press("文件")?;
        app.press("设置…")?;
        app.wait_for("主题配色")?;
        let windows = app.window_ids()?;
        assert!(windows.iter().any(|id| id == "open-deveco-preferences"));
        app.type_text("id:settings-search", "wasm")?;
        app.wait_for("从目录安装")?;
        assert_eq!(app.window_ids()?, windows);
        app.clear("id:settings-search")?;
        app.press("日志")?;
        app.wait_for("日志文件记录等级")?;
        app.press("关闭")?;
        app.wait_for_gone("id:settings-search", Duration::from_secs(1))
    }

    #[component]
    fn DockHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        workspace_shell()
    }

    #[test]
    fn previewer_stays_closed_until_requested() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<DockHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("workspace");
        app.wait_for("预览器")?;
        app.wait_for_gone("收起右侧辅助栏", Duration::from_secs(1))?;
        app.press("预览器")?;
        app.wait_for("刷新预览")?;
        app.press("收起右侧辅助栏")?;
        app.wait_for_gone("刷新预览", Duration::from_secs(1))
    }

    #[test]
    fn terminal_dock_spans_the_workspace_and_restores_after_maximize() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<DockHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("workspace");
        app.wait_for("预览器")?;
        app.press("预览器")?;
        app.wait_for("收起右侧辅助栏")?;
        app.press("终端")?;
        app.wait_for("id:terminal-tab-1")?;
        for width in [1160., 840.] {
            app.set_viewport(Size::new(px(width), px(560.)))?;
            app.wait_for("id:tool-header")?;
            let screen = app.screen();
            let title = screen.layout("id:tool-header")?.unwrap();
            assert_eq!(title.bounds.origin.x, px(40.));
            assert_eq!(title.bounds.size.width, px(width - 80.));
            assert_eq!(title.bounds.size.height, px(40.));
            for selector in ["id:terminal-tab-1", "id:terminal-new", "id:terminal-hide"] {
                let layout = screen.layout(selector)?.unwrap();
                assert!(!layout.clipped, "{selector} clipped at {width}");
            }
        }
        let dock = "id:terminal-dock";
        let original = app.screen().layout(dock)?.unwrap().bounds;
        app.hover("id:tool-header")?;
        app.press("终端选项")?;
        app.press("最大化工具窗口")?;
        assert!(app.screen().layout(dock)?.unwrap().bounds.size.height > original.size.height);
        app.hover("id:tool-header")?;
        app.press("终端选项")?;
        app.press("恢复工具窗口")?;
        assert_eq!(app.screen().layout(dock)?.unwrap().bounds, original);
        app.press("id:tool-header")?;
        app.press("id:tool-header")?;
        assert!(app.screen().layout(dock)?.unwrap().bounds.size.height > original.size.height);
        app.press_key("alt+f12")?;
        app.wait_for_gone("id:terminal-tab-1", Duration::from_secs(1))?;
        app.press_key("alt+f12")?;
        app.wait_for("id:terminal-tab-1")?;
        assert_eq!(app.screen().layout(dock)?.unwrap().bounds, original);
        Ok(())
    }

    #[component]
    fn ToolbarHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        view().w_full().flex_col().child(run_toolbar())
    }

    #[test]
    fn toolbar_adapts_to_resizing_and_keeps_each_action_accessible() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ToolbarHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.0), px(560.0));
        let mut app = Headless::start(config).expect("start toolbar");
        app.wait_for("同步")?;
        for width in [1160.0, 840.0, 1160.0] {
            app.set_viewport(Size::new(px(width), px(560.0)))?;
            app.wait_for("运行")?;
            let mut right = px(0.0);
            for label in ["同步", "构建", "运行", "调试", "检查"] {
                let layout = app
                    .screen()
                    .layout(label)?
                    .ok_or_else(|| format!("{label} has no layout at {width}"))?;
                assert!(!layout.clipped, "{label} clipped at {width}");
                assert!(
                    layout.bounds.origin.x >= right,
                    "{label} overlaps at {width}"
                );
                right = layout.bounds.origin.x + layout.bounds.size.width;
                assert!(right <= px(width), "{label} outside the toolbar at {width}");
            }
            let labels_visible = app.screen().layout_nodes().iter().any(|node| {
                node.text
                    .as_ref()
                    .is_some_and(|layout| layout.text.text == "同步")
            });
            assert_eq!(labels_visible, width > 840.0);
        }
        Ok(())
    }
}
