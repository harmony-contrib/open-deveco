//! DevEco 风格工作区布局壳层：
//! 顶部将可折叠菜单、工程、Git 和运行配置集成到一行窗口标题栏；
//! 两侧工具条之间是三栏编辑区和共用的全宽停靠面板，底部保留全局状态栏。

mod docking;
#[cfg(test)]
mod perf_tests;
pub(crate) mod presentation_assistant;
pub(crate) mod quick_start;
mod stripes;
pub(crate) mod tool_close;
use std::time::Duration;

use crate::store::configurations as profiles;
use nsh_base::{h_resizable, resizable_panel, theme, v_resizable};
use nsh_core::prelude::*;
use nsh_core::{EllipsizeMode, LineHeight};
use open_deveco_core::{BuildMode, BuildTarget, EmulatorCommand, EmulatorStatus};

use crate::controls::{
    badge_pill, command_menu_action, context_menu_action, context_submenu,
    floating_context_menu_layer, hint_tooltip, hint_tooltip_with_shortcut, icon_button,
    icon_menu_action, icon_menu_radio_action, item_background, lucide_icon, menu_divider, popup,
    popup_menu, spinner_icon, stripe_button, tool_title, with_context_menu,
};
use crate::editor::editor_pane;
use crate::i18n::{LanguageOption, tr};
use crate::icons::Lucide;
use crate::modals::{
    actions_popup, file_structure_modal, local_history_modal, mnemonic_modal, recent_files_modal,
    recent_locations_modal, symbol_field, workspace_symbol_modal,
};
use crate::panels::{
    debug_panel, hilog_panel, inspector_body, left_explorer_panel, logs_panel, previewer_body,
    previewer_log_panel, problems_panel, profiler_panel, references_panel, terminal_panel,
};
use crate::store::{self, Activity, BottomTab, LeftToolTab, RightPanelTab};

pub(crate) fn find_in_files() {
    open_search(false, None);
}
pub(crate) fn replace_in_files() {
    open_search(true, None);
}
pub(crate) fn open_search(replace: bool, directory: Option<std::path::PathBuf>) {
    // Switching the active tool unmounts the originating project tree row.
    // Commit its scope while the project context is still live.
    crate::panels::search::open(replace, directory);
    crate::panels::search::show_window();
}

fn safe_mode_banner() -> impl IntoElement {
    when(store::safe_mode_active, || {
        view()
            .test_id("safe-mode-banner")
            .w_full()
            .min_w(px(0.))
            .px_3()
            .py_1p5()
            .flex_row()
            .items_center()
            .gap_2()
            .bg(|| theme().card)
            .border_b_1()
            .border_color(|| theme().border)
            .child(lucide_icon(Lucide::Shield, 15., move || {
                color(crate::theme::warning())
            }))
            .child(
                text(tr("trust.safe_mode_banner"))
                    .flex_1()
                    .min_w(px(0.))
                    .whitespace_normal()
                    .line_height(LineHeight::Normal)
                    .text_size(px(12.))
                    .text_color(|| theme().foreground),
            )
            .child(
                crate::controls::secondary_button(
                    tr("trust.trust_project"),
                    store::trust_current_project,
                )
                .test_id("safe-mode-trust"),
            )
    })
}

fn initial_sync_banner() -> impl IntoElement {
    when(
        || !matches!(store::initial_sync_status(), store::InitialSyncStatus::Idle),
        || {
            view()
                .test_id("initial-sync-banner")
                .w_full()
                .min_w(px(0.))
                .px_3()
                .py_1p5()
                .flex_row()
                .items_center()
                .gap_2()
                .flex_wrap()
                .bg(|| theme().card)
                .border_b_1()
                .border_color(|| theme().border)
                .child(dynamic(move || match store::initial_sync_status() {
                    store::InitialSyncStatus::Running => view()
                        .test_id("initial-sync-progress")
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(crate::controls::spinner_icon(14., || {
                            color(crate::theme::link())
                        }))
                        .child(
                            text(tr("trust.initial_sync_running"))
                                .text_size(px(12.))
                                .text_color(|| theme().foreground),
                        )
                        .into_element(),
                    store::InitialSyncStatus::Failed(detail) => view()
                        .test_id("initial-sync-error")
                        .w_full()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .child(lucide_icon(Lucide::Info, 14., move || {
                            color(theme().destructive)
                        }))
                        .child(
                            text(detail)
                                .flex_1()
                                .min_w(px(0.))
                                .whitespace_normal()
                                .line_height(LineHeight::Normal)
                                .text_size(px(12.))
                                .text_color(|| theme().destructive),
                        )
                        .child(
                            crate::controls::secondary_button(
                                tr("trust.retry"),
                                store::retry_initial_sync,
                            )
                            .test_id("initial-sync-retry"),
                        )
                        .into_element(),
                    store::InitialSyncStatus::Idle => view().hidden().into_element(),
                }))
        },
    )
}

/// 构建 DevEco Studio 工作区布局。
fn transient_escape_ui() -> bool {
    store::quick_popups_open()
        || store::showing_actions()
        || store::editing_symbol()
        || store::hover_tooltip().is_some()
        || store::signature_help().is_some()
        || store::quick_eval().is_some()
        || store::ai::edit::active(false)
        || store::ai::edit::active(true)
        || store::ai::question::active(false)
        || store::ai::question::active(true)
        || crate::editor::find::is_open()
        || store::source::visible()
        || store::source::reference::form().with(|f| f.visible)
        || crate::controls::any_overlay_open()
}

pub fn workspace_shell() -> impl IntoElement {
    store::bind_workspace_window(nsh_core::element::desktop::current_window());
    store::git::watch();
    store::vision::watch(false);
    store::vision::watch(true);
    store::watch_inlay_hints(false);
    store::watch_inlay_hints(true);
    store::watch_semantics(false);
    store::watch_semantics(true);
    let view_debugging_target = computed(store::view_debugging::available_target);
    effect(move || {
        let _ = view_debugging_target.get();
        store::view_debugging::sync();
    });
    crate::plugins::bind_shortcuts();
    let immersive = computed(|| store::presentation_mode_active() || store::zen_mode_active());
    effect(move || {
        if !immersive.get() {
            return;
        }
        let handle = nsh_core::element::on_key_with_handle(
            "escape",
            nsh_core::element::KeyOptions {
                when: nsh_core::keymap::When::Always,
                ..Default::default()
            },
            move |_| {
                if !crate::modals::is_open() && !transient_escape_ui() {
                    if store::presentation_mode_active() {
                        store::exit_presentation_mode();
                    } else if store::zen_mode_active() {
                        store::exit_zen_mode();
                    }
                }
            },
        );
        effect(move || {
            handle.set_pass_through(crate::modals::is_open() || transient_escape_ui());
        });
    });
    let shift = crate::projects::local::<crate::workbench::DoubleShift>();
    let _watch_poll = set_interval(Duration::from_millis(500), store::poll_workspace_fs_changes);
    let _stream_poll = set_interval(Duration::from_millis(120), store::poll_runtime_streams);

    view()
        .can_drop(crate::editor::group_tabs::accepts_tab)
        .on_drop(crate::editor::group_tabs::detach_drop)
        .on_key_down(move |e: &nsh_core::KeyEvent| {
            if e.key.as_ref() == "Escape" && !e.is_composing && !crate::modals::is_open() {
                let transient = transient_escape_ui();
                store::ai::dismiss_inline();
                store::ai::edit::cancel();
                store::ai::question::cancel();
                store::clear_hover_tooltip();
                store::hide_signature();
                store::close_quick_eval();
                if !transient {
                    if store::presentation_mode_active() {
                        store::exit_presentation_mode();
                    } else if store::zen_mode_active() {
                        store::exit_zen_mode();
                    }
                }
            }
            crate::workbench::key(shift, e)
        })
        .on_key_up(move |e: &nsh_core::KeyEvent| crate::workbench::key(shift, e))
        .on_mouse_move(move |e: &nsh_core::MouseEvent| {
            crate::workbench::modifiers(shift, e.modifiers, e.pressed_button.is_some())
        })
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
        .child(safe_mode_banner())
        .child(initial_sync_banner())
        .child(docking::work_area())
        .child(when(store::status_bar_visible, status_bar).otherwise(tasks::without_status_bar))
        .child(when(store::editing_symbol, symbol_field))
        .child(when(store::showing_actions, actions_popup))
        .child(when(store::cpp::visible, crate::modals::cpp::dialog))
        .child(when(
            store::show_workspace_symbol_modal,
            workspace_symbol_modal,
        ))
        .child(when(store::structure::popup_open, file_structure_modal))
        .child(when(store::navigation::mnemonic_open, mnemonic_modal))
        .child(when(
            store::navigation::recent_locations_open,
            recent_locations_modal,
        ))
        .child(when(
            store::navigation::recent_files_open,
            recent_files_modal,
        ))
        .child(when(
            store::refactor::visible,
            crate::modals::refactor_dialog,
        ))
        .child(when(
            store::refactor_preview_visible,
            crate::modals::refactor_preview_dialog,
        ))
        .child(when(store::undo_prompt_visible, crate::modals::undo_dialog))
        .child(when(
            store::migration::settings_open,
            crate::panels::migration::settings,
        ))
        .child(when(
            store::source::visible,
            crate::panels::source::editor_popup,
        ))
        .child(when(
            crate::editor::templates::catalog_open,
            crate::modals::template_modal,
        ))
        .child(when(
            crate::modals::reformat::is_open,
            crate::modals::reformat::reformat_dialog,
        ))
        .child(when(
            crate::modals::run_anything::is_open,
            crate::modals::run_anything::dialog,
        ))
        .child(when(
            || store::source::reference::form().with(|f| f.visible),
            crate::panels::source::doc_popup,
        ))
        .child(local_history_modal())
        .child(crate::companion::layer())
        .child(crate::editor::compare::compare_modal())
        .child(when(
            crate::editor::close::is_open,
            crate::editor::close::dialog,
        ))
        .child(when(
            crate::store::format::encoding_reload_open,
            crate::editor::reload::dialog,
        ))
        .child(when(crate::plugins::vcs::workflows::visible, || {
            crate::modals::dismiss_on_escape(crate::plugins::vcs::workflows::close);
            dynamic(crate::plugins::vcs::workflows::dialog)
        }))
        .child(when(crate::plugins::vcs::merge::listing, || {
            dynamic(crate::plugins::vcs::merge::conflicts)
        }))
        .child(when(crate::plugins::vcs::merge::prompting, || {
            dynamic(crate::plugins::vcs::merge::continue_dialog)
        }))
        .child(when(
            crate::plugins::vcs::annotate::affected_open,
            crate::plugins::vcs::annotate::affected_dialog,
        ))
        .child(when(
            move || store::hover_tooltip().is_some(),
            hover_tooltip_popup,
        ))
        .child(when(
            store::quick_doc_open,
            crate::modals::documentation::quick_doc_popup,
        ))
        .child(when(
            store::quick_def_open,
            crate::modals::documentation::quick_definition_popup,
        ))
        .child(when(
            store::type_info_open,
            crate::modals::documentation::type_info_popup,
        ))
        .child(when(
            move || store::quick_eval().is_some(),
            quick_eval_popup,
        ))
        .child(crate::modals::scratch::dialog())
        .child(crate::modals::module_load::dialog())
        .child(crate::windows::configurations::delete_dialog())
        .child(when(
            store::dock::close_confirm_in_workspace,
            tool_close::dialog,
        ))
        .child(presentation_assistant::overlay())
        .child(floating_context_menu_layer())
}

pub(crate) fn quick_eval_popup() -> impl IntoElement {
    overlay()
        .anchor_point(|| {
            store::quick_eval()
                .map(|entry| Point::new(px(entry.x), px(entry.y)))
                .unwrap_or_default()
        })
        .placement(Placement::Bottom)
        .align(Align::Start)
        .offset(px(10.))
        .margin(px(5.))
        .on_press_outside(|_: &Point<Points>| store::close_quick_eval())
        .on_cancel(store::close_quick_eval)
        .child(
            view()
                .test_id("debugger.quick_evaluate_popup")
                .w(px(380.))
                .max_w(relative(1.))
                .flex_col()
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .px_2()
                        .py_1()
                        .border_b_1()
                        .border_color(|| theme().border)
                        .child(
                            text(|| -> SharedString {
                                store::quick_eval()
                                    .map(|entry| SharedString::from(entry.expression))
                                    .unwrap_or_default()
                            })
                            .test_id("debugger.quick_evaluate_expression")
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .font_family("monospace")
                            .text_size(px(12.)),
                        )
                        .child(
                            icon_button(
                                Lucide::X,
                                tr("debugger.cancel"),
                                || false,
                                store::close_quick_eval,
                            )
                            .test_id("debugger.quick_evaluate_close"),
                        ),
                )
                .child(scroll().w_full().max_h(px(240.)).child(
                    view().w_full().min_h(px(36.)).p_1p5().child(dynamic(|| {
                        let Some(entry) = store::quick_eval() else {
                            return view().into_element();
                        };
                        match entry.state {
                            store::QuickEvalState::Pending => {
                                text(crate::i18n::tr("debugger.evaluating"))
                                    .text_size(px(12.))
                                    .text_color(|| theme().muted_foreground)
                                    .into_element()
                            }
                            store::QuickEvalState::Error(error) => text(error)
                                .test_id("debugger.quick_evaluate_error")
                                .text_size(px(12.))
                                .text_color(|| theme().destructive)
                                .into_element(),
                            store::QuickEvalState::Result(variable, revision) => {
                                crate::panels::debug::variable_tree_row(variable, revision, 0)
                            }
                        }
                    })),
                ))
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .px_2()
                        .py_1()
                        .border_t_1()
                        .border_color(|| theme().border)
                        .child(
                            crate::controls::secondary_button(
                                tr("debugger.add_to_watches"),
                                || {
                                    if let Some(entry) = store::quick_eval() {
                                        store::add_watch(entry.expression);
                                    }
                                },
                            )
                            .test_id("debugger.quick_evaluate_add_watch"),
                        ),
                ),
        )
}

pub(crate) fn hover_tooltip_popup() -> impl IntoElement {
    use nsh_base::text_view::{Image, Parser, TextView, TextViewImageContext};

    fn action(key: &'static str, on_press: fn()) -> impl IntoElement {
        crate::controls::button()
            .test_id(key)
            .on_press(on_press)
            .h(px(24.))
            .px_1p5()
            .rounded(px(3.))
            .hover(|s| s.bg(|| theme().accent))
            .child(text(tr(key)).text_size(px(12.)).text_color(|| theme().ring))
    }

    let body = component_ref::<TextView>();
    overlay()
        .anchor_point(|| {
            store::hover_tooltip()
                .map(|t| Point::new(px(t.x), px(t.y)))
                .unwrap_or_default()
        })
        .placement(Placement::Top)
        .align(Align::Start)
        .offset(px(10.))
        .margin(px(5.))
        .on_press_outside(|_: &Point<Points>| store::dismiss_hover_tooltip_outside())
        .on_cancel(store::clear_hover_tooltip)
        .child(
            view()
                .test_id("editor-hover")
                .w(px(480.))
                .max_w(relative(1.))
                .flex_col()
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .on_mouse_enter(|_: &MouseEvent| store::enter_hover_tooltip())
                .on_mouse_leave(|_: &MouseEvent| store::exit_hover_tooltip())
                .child(when(
                    || store::hover_tooltip().is_some_and(|t| t.debug_var.is_some()),
                    || {
                        view()
                            .w_full()
                            .flex_col()
                            .p_1p5()
                            .border_b_1()
                            .border_color(|| theme().border)
                            .child(scroll().w_full().max_h(px(180.)).child(dynamic(|| {
                                let Some((var, revision)) =
                                    store::hover_tooltip().and_then(|t| t.debug_var)
                                else {
                                    return view().into_element();
                                };
                                let source = store::hover_source_location();
                                crate::panels::debug::variable_tree_row_at(var, revision, 0, source)
                            })))
                    },
                ))
                .child(
                    scroll().w_full().max_h(px(300.)).min_h(px(0.)).child(
                        view()
                            .w_full()
                            .p_2p5()
                            .flex_col()
                            .gap_2()
                            .child(dynamic(|| {
                                let Some(doc) = store::hover_tooltip().and_then(|tip| tip.doc)
                                else {
                                    return view().into_element();
                                };
                                let mut column = view().w_full().flex_col().gap_2();
                                if crate::modals::documentation::has_badges(&doc.metadata) {
                                    column = column.child(
                                        crate::modals::documentation::metadata_badges(
                                            "editor-hover",
                                            &doc.metadata,
                                        ),
                                    );
                                }
                                if !doc.links.is_empty() {
                                    column = column.child(crate::modals::documentation::links_row(
                                        "editor-hover",
                                        doc.links.clone(),
                                        store::hover_doc_link,
                                    ));
                                }
                                column.into_element()
                            }))
                            .child(
                                nsh_base::text_view()
                                    .component_ref(&body)
                                    .markdown(|| store::hover_tooltip().map(|t| t.text))
                                    .selectable(true)
                                    .on_link_press(
                                        |event: &nsh_base::text_view::TextViewLinkPressEvent| {
                                            store::hover_doc_link(event.url.to_string());
                                        },
                                    )
                                    // Reading language-server docs must not fetch external images.
                                    .render_image(
                                        |ctx: &nsh_core::element::InContext<
                                            Image,
                                            TextViewImageContext,
                                        >| {
                                            text(ctx.0.alt.clone())
                                        },
                                    ),
                            ),
                    ),
                )
                .child(
                    view()
                        .w_full()
                        .flex_row()
                        .items_center()
                        .px_1p5()
                        .py_1()
                        .border_t_1()
                        .border_color(|| theme().border)
                        .child(
                            view()
                                .flex_1()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .child(when(
                                    || {
                                        store::hover_tooltip()
                                            .is_some_and(|t| t.debug_var.is_some())
                                    },
                                    || {
                                        action("debugger.add_watch", || {
                                            if let Some((var, _)) =
                                                store::hover_tooltip().and_then(|t| t.debug_var)
                                            {
                                                store::add_watch(var.name);
                                            }
                                        })
                                    },
                                ))
                                .child(when(
                                    || store::hover_tooltip().is_some_and(|t| t.has_diagnostics),
                                    || action("modals.code_actions_title", store::hover_fix),
                                ))
                                .child(when(
                                    || store::hover_tooltip().is_some_and(|t| t.symbol.is_some()),
                                    || action("source.show_api", store::hover_reference),
                                ))
                                .child(when(
                                    || store::hover_tooltip().is_some_and(|t| t.doc.is_some()),
                                    || {
                                        action(
                                            "documentation.open_definition",
                                            store::hover_open_source,
                                        )
                                    },
                                ))
                                .child(when(
                                    || store::hover_tooltip().is_some_and(|t| t.doc.is_some()),
                                    || {
                                        action(
                                            "documentation.edit_source",
                                            store::hover_open_source,
                                        )
                                    },
                                ))
                                .child(when(
                                    || store::hover_tooltip().is_some_and(|t| t.doc.is_some()),
                                    || {
                                        action(
                                            "documentation.open_in_tool_window",
                                            store::hover_pin_to_tool_window,
                                        )
                                    },
                                ))
                                .child(when(
                                    || {
                                        store::hover_tooltip()
                                            .is_some_and(|t| !t.doc_back.is_empty())
                                    },
                                    || action("documentation.back", store::hover_doc_back),
                                ))
                                .child(when(
                                    || {
                                        store::hover_tooltip()
                                            .is_some_and(|t| !t.doc_forward.is_empty())
                                    },
                                    || action("documentation.forward", store::hover_doc_forward),
                                ))
                                .child(when(
                                    || store::hover_tooltip().is_some_and(|t| t.doc.is_some()),
                                    || action("documentation.pin", store::toggle_hover_doc_pin),
                                )),
                        )
                        .child(icon_button(
                            Lucide::Copy,
                            tr("context.copy"),
                            || false,
                            move || {
                                let Some(tip) = store::hover_tooltip() else {
                                    return;
                                };
                                let selected = body
                                    .api::<nsh_base::text_view::TextViewApi>()
                                    .map(|t| t.selected_text(None))
                                    .unwrap_or_default();
                                let value = if selected.is_empty() {
                                    Parser::new().markdown(&tip.text).plain_text()
                                } else {
                                    selected
                                };
                                drop(set_clipboard_text(value));
                            },
                        )),
                ),
        )
}

use crate::app_menu::{expanded_menu, main_menu};
pub(crate) mod tasks;

fn toolbar_action(icon: Lucide, key: &'static str, on_press: fn()) -> nsh_base::ButtonElement {
    toolbar_action_with_hint(
        icon,
        key,
        tr(key),
        hint_tooltip_with_shortcut(key),
        on_press,
    )
}

fn toolbar_action_with_hint(
    icon: Lucide,
    key: &'static str,
    label: impl Fn() -> SharedString + 'static,
    tooltip: nsh_base::TooltipElement,
    on_press: fn(),
) -> nsh_base::ButtonElement {
    nsh_base::button()
        .test_id(key)
        .accessibility_label(move || Some(label()))
        .tooltip(tooltip)
        .on_press(on_press)
        .cursor_pointer()
        .disabled_style(|s| s.opacity(0.4))
        .w(px(30.))
        .h(px(30.))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(|| theme().radius)
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(lucide_icon(icon, 17., move || {
            color(match icon {
                Lucide::Square => theme().destructive,
                Lucide::Play | Lucide::Bug | Lucide::RotateCw => {
                    crate::icons::Tone::Success.color()
                }
                _ => theme().sidebar_foreground,
            })
        }))
}

fn project_menu_entry(name: SharedString, path: SharedString) -> View {
    view()
        .w(px(314.))
        .min_w(px(0.))
        .px_2()
        .py_1p5()
        .flex_row()
        .gap_2()
        .items_center()
        .child(lucide_icon(Lucide::FolderRoot, 17., || color(theme().ring)))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .flex_col()
                .gap_0p5()
                .child(
                    text(name)
                        .w_full()
                        .truncate()
                        .text_size(px(13.5))
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(open_deveco_core::path::display_path(std::path::Path::new(
                        path.as_str(),
                    )))
                    .w_full()
                    .number_of_lines(1u32)
                    .text_overflow(EllipsizeMode::Middle)
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground),
                ),
        )
}

fn project_menu_heading(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .px_2()
        .py_1()
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(|| theme().muted_foreground)
}

fn project_label() -> SharedString {
    crate::controls::project_label(store::project_name(), &store::current_project_root())
}

fn project_root() -> SharedString {
    store::current_project_root().display().to_string().into()
}

fn project_menu(max_width: Memo<f32>) -> impl IntoElement {
    crate::controls::popup_menu()
        .trigger(
            view()
                .test_id("toolbar.project")
                .accessible(true)
                .focusable(true)
                .cursor_pointer()
                .min_w(px(0.))
                .overflow_hidden()
                .max_w(move || px(max_width.get()))
                .min_h(px(30.))
                .py_1()
                .px_1()
                .flex_row()
                .items_center()
                .gap_1p5()
                .rounded(|| theme().radius)
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(|| {
                    SharedString::from(store::current_project_root().display().to_string())
                }))
                .child(crate::controls::project_badge(project_label, project_root))
                .child(
                    text(project_label)
                        .min_w(px(0.))
                        .flex_shrink(1.)
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(14.))
                        .text_color(|| theme().foreground),
                )
                .child(lucide_icon(Lucide::ChevronDown, 12., || {
                    color(theme().muted_foreground)
                })),
        )
        .child(project_menu_heading("menu.open_projects"))
        .child(dynamic(|| {
            project_menu_entry(
                project_label(),
                store::current_project_root().display().to_string().into(),
            )
        }))
        .child(when(crate::companion::supported, || {
            command_menu_action(
                Some(Lucide::Laptop),
                "companion.title",
                crate::companion::show,
            )
        }))
        .child(when(
            || !store::other_recent_projects().is_empty(),
            || {
                view()
                    .flex_col()
                    .child(menu_divider())
                    .child(project_menu_heading("menu.recent"))
                    .child(each(
                        || {
                            store::other_recent_projects()
                                .into_iter()
                                .take(5)
                                .collect::<Vec<_>>()
                        },
                        |project| project.path.clone(),
                        |item, _| {
                            let project = item.get_untracked();
                            let path = project.path.clone();
                            nsh_base::menu_item()
                                .on_select(move || store::open_recent_project(&path))
                                .rounded(px(4.))
                                .hover(|s| s.bg(|| theme().accent))
                                .child(project_menu_entry(project.name, project.path))
                        },
                    ))
            },
        ))
        .child(menu_divider())
        .child(command_menu_action(
            Some(Lucide::FolderOpen),
            "menu.open_project",
            store::open_project_dialog,
        ))
        .child(command_menu_action(
            Some(Lucide::Plus),
            "menu.new_project",
            store::open_new_project_modal,
        ))
        .child(command_menu_action(
            Some(Lucide::FolderPlus),
            "vcs.attach",
            store::attach_folders,
        ))
        .child(menu_divider())
        .child(command_menu_action(
            Some(Lucide::House),
            "menu.back_welcome",
            store::back_to_welcome,
        ))
}

mod toolbar;
mod toolbar_customize;
mod toolbar_quick_add;
use toolbar::menu_bar_row;

fn build_packaging_and_analysis_items() -> Vec<AnyElement> {
    vec![
        command_menu_action(
            Some(Lucide::KeyRound),
            "signing.wizard",
            crate::windows::signing::open_wizard,
        )
        .disabled(store::build_busy)
        .into_element(),
        command_menu_action(
            Some(Lucide::ShieldCheck),
            "release.title",
            crate::windows::signing::open_release,
        )
        .disabled(store::build_busy)
        .into_element(),
        command_menu_action(
            Some(Lucide::FileSliders),
            "release.helper",
            crate::windows::signing::open_rules,
        )
        .disabled(store::build_busy)
        .into_element(),
        command_menu_action(
            Some(Lucide::Upload),
            "signing.upload",
            crate::windows::signing::open_upload,
        )
        .disabled(store::build_busy)
        .into_element(),
        menu_divider().into_element(),
        command_menu_action(Some(Lucide::Eraser), "run_config.clean", store::clean)
            .disabled(store::build_busy)
            .into_element(),
        command_menu_action(Some(Lucide::RotateCw), "run_config.rebuild", store::rebuild)
            .disabled(store::build_busy)
            .into_element(),
        menu_divider().into_element(),
        command_menu_action(Some(Lucide::Gauge), "analysis.build", store::analysis::show)
            .into_element(),
        command_menu_action(
            Some(Lucide::PackageSearch),
            "analysis.package",
            store::analysis::choose_package,
        )
        .into_element(),
    ]
}

fn deploy_action_label(key: &'static str) -> SharedString {
    if store::run_output::stopping() && matches!(key, "toolbar.run" | "toolbar.debug") {
        format!(
            "{} ({})",
            nsh_core::t!(key),
            nsh_core::t!("run_output.stopping")
        )
        .into()
    } else {
        nsh_core::t!(key).into()
    }
}

fn deploy_disabled_reason(key: &'static str) -> Option<&'static str> {
    match key {
        "toolbar.run" => store::arkui_x::run_disabled_reason(store::active_target()),
        "toolbar.debug" => profiles::active_debug_disabled_reason(),
        _ => None,
    }
}

fn deploy_action_tooltip(
    key: &'static str,
    base: impl Fn() -> SharedString,
    reason: impl Fn() -> Option<&'static str>,
) -> SharedString {
    if store::run_output::stopping() {
        deploy_action_label(key)
    } else if let Some(reason) = reason() {
        format!("{} — {}", base(), nsh_core::t!(reason)).into()
    } else {
        base()
    }
}

fn task_action(
    icon: Lucide,
    key: &'static str,
    run: fn(),
    active: fn(Option<Activity>) -> bool,
) -> impl IntoElement {
    when(
        move || active(store::activity()),
        move || {
            view()
                .test_id(&format!("{key}.progress"))
                .accessible(true)
                .label(store::progress_label)
                .tooltip(hint_tooltip(store::progress_label))
                .size(px(30.))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(|| theme().radius)
                .bg(|| theme().ring.opacity(0.12))
                .child(spinner_icon(17., || color(theme().ring)))
        },
    )
    .otherwise(move || {
        let deploy_action = matches!(key, "toolbar.run" | "toolbar.debug");
        let disabled = move || {
            store::build_busy()
                || (deploy_action && (!profiles::has_active() || store::run_output::stopping()))
                || match key {
                    "toolbar.debug" => !profiles::can_debug_active(),
                    "toolbar.run" => !store::arkui_x::allows_run(),
                    _ => false,
                }
        };
        if deploy_action {
            let tip = hint_tooltip(move || {
                deploy_action_tooltip(key, crate::controls::action_hint(key), move || {
                    deploy_disabled_reason(key)
                })
            });
            toolbar_action_with_hint(icon, key, move || deploy_action_label(key), tip, run)
                .disabled(disabled)
        } else {
            toolbar_action(icon, key, run).disabled(disabled)
        }
    })
}

fn toolbar_selector(
    id: &'static str,
    max_width: impl Fn() -> Points + Copy + 'static,
    hint: impl IntoReactive<SharedString>,
    leading: impl IntoElement,
    label: impl IntoReactive<SharedString>,
) -> View {
    let label = label.into_reactive();
    view()
        .test_id(id)
        .accessible(true)
        .label(label.clone())
        .focusable(true)
        .cursor_pointer()
        .min_h(px(30.))
        .py_1()
        .min_w(px(0.))
        .max_w(max_width)
        .overflow_hidden()
        .px_2()
        .flex_row()
        .items_center()
        .gap_1p5()
        .rounded(|| theme().radius)
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .tooltip(hint_tooltip(hint))
        .child(leading)
        .child(
            text(label)
                .test_id(&format!("{id}.label"))
                .min_w(px(0.))
                .flex_shrink(1.)
                .truncate()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().foreground),
        )
        .child(lucide_icon(Lucide::ChevronDown, 11., || {
            color(theme().muted_foreground)
        }))
}

fn inline_mini_button(
    icon: Lucide,
    tint: impl Fn() -> AdaptiveColor + Copy + 'static,
    tip: impl IntoReactive<SharedString>,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    let tip = tip.into_reactive();
    nsh_base::button()
        .accessibility_label(tip.clone().map(Some))
        .on_press(on_press)
        .disabled(disabled)
        .w(px(22.))
        .h(px(22.))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .cursor_pointer()
        .style_when(disabled, |s| s.opacity(0.35))
        .hover(|s| s.bg(|| theme().sidebar_primary))
        .focus_visible(|s| {
            s.bg(|| theme().sidebar_primary)
                .outline(px(2.))
                .outline_color(|| theme().ring)
        })
        .tooltip(hint_tooltip(tip))
        .child(lucide_icon(icon, 13., move || color(tint())))
}

/// The popover is a transient surface. Keep dispatch and sizing on the
/// trigger so closing it cannot move an action to a different project.
#[derive(Clone, Copy)]
struct ToolbarPopup {
    owner: Owner,
    shown: Signal<bool>,
    room: Signal<Option<Points>>,
}

impl ToolbarPopup {
    fn new() -> Self {
        Self {
            owner: Owner::current(),
            shown: signal(false),
            room: signal(None),
        }
    }

    fn dispatch(self, action: impl FnOnce()) {
        self.shown.set(false);
        self.owner.run(action);
    }

    fn surface(self) -> nsh_base::PopoverElement {
        popup(Placement::Bottom)
            .align(Align::Start)
            .open(move || Some(self.shown.get()))
            .on_open_change(move |event: &nsh_base::PopoverEvent| {
                if let nsh_base::PopoverEvent::OpenChange(value, _) = event {
                    self.shown.set(*value);
                }
            })
            .on_position(move |event: &nsh_base::PopoverEvent| {
                if let nsh_base::PopoverEvent::Position(_, _, available) = event {
                    self.room.set(Some(available.height));
                }
            })
    }

    fn actions(self, id: &'static str, width: f32, content: View) -> impl IntoElement {
        scroll()
            .test_id(id)
            .w(move || {
                let base = width * crate::controls::text_scale().min(2.0);
                px(base.min((nsh_core::element::window().width.0 - 24.0).max(width)))
            })
            .max_h(move || {
                let height = self
                    .room
                    .get()
                    .unwrap_or_else(|| nsh_core::element::window().height);
                Length::from((height - px(2.)).max(px(0.)))
            })
            .child(content)
    }
}

fn popup_row_action(
    icon: Lucide,
    tint: impl Fn() -> AdaptiveColor + Copy + 'static,
    label: impl IntoReactive<SharedString>,
    shortcut: Option<SharedString>,
    disabled: impl Fn() -> bool + Copy + 'static,
    menu: ToolbarPopup,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    nsh_base::button()
        .disabled(disabled)
        .on_press(move || {
            menu.dispatch(&on_press);
        })
        .min_h(px(27.))
        .py_1()
        .w_full()
        .px_2()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .rounded(px(4.))
        .cursor_pointer()
        .style_when(disabled, |s| s.opacity(0.45))
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .flex_row()
                .items_center()
                .gap_2()
                .child(lucide_icon(icon, 13.5, move || color(tint())))
                .child(
                    text(label)
                        .min_w(px(0.))
                        .flex_1()
                        .whitespace_normal()
                        .text_size(px(12.5))
                        .text_color(|| theme().popover_foreground),
                ),
        )
        .when_some(shortcut.filter(|s| !s.is_empty()), |v, keys| {
            v.child(
                text(keys)
                    .flex_shrink(1.)
                    .min_w(px(0.))
                    .whitespace_normal()
                    .text_size(px(11.))
                    .text_color(|| theme().muted_foreground),
            )
        })
}

fn popup_command_action(
    icon: Lucide,
    key: &'static str,
    disabled: impl Fn() -> bool + Copy + 'static,
    menu: ToolbarPopup,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    let shortcut = crate::controls::command_shortcut_label(key);
    popup_row_action(
        icon,
        || theme().muted_foreground,
        tr(key),
        (!shortcut.is_empty()).then_some(shortcut),
        disabled,
        menu,
        on_press,
    )
}

fn device_form_icon(name: &str, id: &str, kind_hint: Option<&str>) -> Lucide {
    let kind = kind_hint.unwrap_or("").to_ascii_lowercase();
    let combined = format!("{name} {id}").to_ascii_lowercase();
    if kind.contains("tablet") || combined.contains("tablet") || combined.contains("matepad") {
        Lucide::Tablet
    } else if kind.contains("2in1") || combined.contains("2in1") || combined.contains("pc") {
        Lucide::Laptop
    } else if kind.contains("wearable") || combined.contains("watch") {
        Lucide::Watch
    } else if kind.contains("tv") {
        Lucide::Tv
    } else if combined.contains("emulator") || id.starts_with("127.0.0.1:") {
        Lucide::MonitorSmartphone
    } else {
        Lucide::Smartphone
    }
}

pub(crate) fn device_menu(max_width: impl Fn() -> Points + Copy + 'static) -> impl IntoElement {
    use store::arkui_x as cross;
    let selected = computed(|| {
        cross::active().map(|t| {
            (
                t,
                store::current_project_root(),
                store::current_toolchain().arkui_x,
            )
        })
    });
    dynamic(move || {
        let Some((target, _, _)) = selected.get() else {
            return vec![harmony_devices(max_width).into_element()];
        };
        untracked(|| cross::refresh(target));
        vec![
            dynamic(move || {
                let mut items: Vec<AnyElement> = cross::choices()
                    .into_iter()
                    .map(|device| {
                        let id = device.id.clone();
                        icon_menu_radio_action(
                            move || cross::selected().as_ref() == Some(&id),
                            format!("{} · {}", device.name, device.id),
                            move || cross::select(&device.id),
                        )
                        .into_element()
                    })
                    .collect();
                let mut error = cross::device_error();
                if error.is_empty() && items.is_empty() && target.can_run() {
                    error = nsh_core::t!("cross.no_devices");
                }
                if !error.is_empty() {
                    items.push(
                        crate::controls::menu_action(error, || {})
                            .disabled(true)
                            .into_element(),
                    );
                }
                if target.can_run() {
                    items.push(
                        command_menu_action(
                            Some(Lucide::RefreshCw),
                            "panels.refresh_devices",
                            move || cross::refresh(target),
                        )
                        .into_element(),
                    );
                }
                items.push(
                    command_menu_action(
                        Some(Lucide::Settings),
                        "cross.title",
                        cross::open_settings,
                    )
                    .into_element(),
                );
                vec![
                    crate::controls::config_menu(
                        Lucide::Smartphone,
                        cross::device_label,
                        max_width,
                        items,
                    )
                    .into_element(),
                ]
            })
            .into_element(),
        ]
    })
}

fn emulator_menu_row(
    emulator: open_deveco_core::EmulatorInstance,
    menu: ToolbarPopup,
    available: bool,
) -> AnyElement {
    let emu_id = emulator.id.clone();
    let kind_icon = device_form_icon(&emulator.spec.name, &emulator.id, Some(&emulator.spec.kind));
    let status_key = match emulator.status {
        EmulatorStatus::Running => "emulator.running",
        EmulatorStatus::Starting => "emulator.starting",
        EmulatorStatus::Stopping => "emulator.stopping",
        EmulatorStatus::Error => "emulator.error",
        EmulatorStatus::Stopped => "emulator.stopped",
    };
    let running = emulator.status == EmulatorStatus::Running;
    let stopping = emulator.status == EmulatorStatus::Stopping;
    let ready = matches!(
        emulator.status,
        EmulatorStatus::Stopped | EmulatorStatus::Error
    );
    let for_controls = emulator.clone();
    let start_id = emu_id.clone();
    let cold_id = emu_id.clone();
    let stop_id = emu_id.clone();
    let mut controls = view().flex_row().items_center().gap_1();
    if available {
        controls = controls
            .child(
                inline_mini_button(
                    Lucide::Play,
                    || crate::icons::Tone::Success.color(),
                    tr("emulator.start"),
                    move || !ready || store::emulator::busy(),
                    move || {
                        menu.dispatch(|| {
                            store::emulator::start(start_id.clone(), false);
                        })
                    },
                )
                .test_id(&format!("toolbar.emulator.start-{emu_id}")),
            )
            .child(
                inline_mini_button(
                    Lucide::RotateCw,
                    || theme().muted_foreground,
                    tr("emulator.cold"),
                    move || !ready || store::emulator::busy(),
                    move || {
                        menu.dispatch(|| {
                            store::emulator::start(cold_id.clone(), true);
                        })
                    },
                )
                .test_id(&format!("toolbar.emulator.cold-{emu_id}")),
            );
    } else {
        if running {
            controls = controls.child(
                inline_mini_button(
                    Lucide::SlidersHorizontal,
                    || theme().muted_foreground,
                    tr("extended.title"),
                    store::emulator::busy,
                    move || {
                        menu.dispatch(|| {
                            store::open_device_window();
                            store::emulator::action(
                                for_controls.clone(),
                                store::emulator::Page::Controls,
                            );
                        })
                    },
                )
                .test_id(&format!("toolbar.emulator.extended-{emu_id}")),
            );
        }
        controls = controls.child(
            inline_mini_button(
                Lucide::Square,
                || theme().destructive,
                tr("emulator.stop"),
                move || store::emulator::busy() || stopping,
                move || {
                    menu.dispatch(|| {
                        store::emulator::execute(EmulatorCommand::Stop(stop_id.clone()));
                    })
                },
            )
            .test_id(&format!("toolbar.emulator.stop-{emu_id}")),
        );
    }
    view()
        .test_id(&format!("toolbar.emulator.row-{emu_id}"))
        .min_h(px(36.))
        .py_1()
        .w_full()
        .px_2()
        .flex_row()
        .items_center()
        .gap_2()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .child(lucide_icon(kind_icon, 15., move || {
            color(if running {
                crate::icons::Tone::Success.color()
            } else {
                theme().muted_foreground
            })
        }))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .flex_col()
                .child(
                    text(emulator.spec.name)
                        .w_full()
                        .truncate()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(|| theme().popover_foreground),
                )
                .child(
                    text(tr(status_key))
                        .w_full()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(controls)
        .into_element()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SimulatorTarget {
    LiteWearable,
    SmartVision,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SimulatorStatus {
    Ready,
    ToolMissing,
    Unsupported,
}

impl SimulatorTarget {
    const ALL: [Self; 2] = [Self::LiteWearable, Self::SmartVision];

    fn id(self) -> &'static str {
        match self {
            Self::LiteWearable => "lite-wearable",
            Self::SmartVision => "smart-vision",
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::LiteWearable => "inline.lite_wearable_simulator",
            Self::SmartVision => "inline.smart_vision_simulator",
        }
    }

    fn icon(self) -> Lucide {
        match self {
            Self::LiteWearable => Lucide::Watch,
            Self::SmartVision => Lucide::Tv,
        }
    }

    fn matches_device_type(self, raw: &str) -> bool {
        let normalized: String = raw
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match self {
            Self::LiteWearable => normalized == "litewearable",
            Self::SmartVision => normalized == "smartvision",
        }
    }
}

fn simulator_tool_available(
    target: SimulatorTarget,
    toolchain: &open_deveco_core::ToolchainSettings,
) -> bool {
    let previewer_present = toolchain
        .previewer_path
        .as_deref()
        .is_some_and(|p| !p.trim().is_empty() && std::path::Path::new(p.trim()).is_file());
    if previewer_present {
        // Lite Wearable / Smart Vision require their dedicated simulator binary
        // rather than silently treating the generic phone previewer as connected.
        let p = toolchain
            .previewer_path
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let needle = match target {
            SimulatorTarget::LiteWearable => "lite",
            SimulatorTarget::SmartVision => "vision",
        };
        if p.contains(needle) {
            return true;
        }
    }
    let Some(sdk) = toolchain
        .sdk_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    let root = std::path::Path::new(sdk);
    let candidates: &[&str] = match target {
        SimulatorTarget::LiteWearable => &[
            "hmscore/previewer/liteWearable",
            "previewer/liteWearable",
            "openharmony/previewer/common/bin/lite_previewer",
            "default/openharmony/previewer/common/bin/lite_previewer",
        ],
        SimulatorTarget::SmartVision => &[
            "hmscore/previewer/smartVision",
            "previewer/smartVision",
            "openharmony/previewer/common/bin/smart_vision_previewer",
            "default/openharmony/previewer/common/bin/smart_vision_previewer",
        ],
    };
    candidates.iter().any(|rel| root.join(rel).exists())
}

fn simulator_target_status(
    target: SimulatorTarget,
    device_types: &[String],
    tool_available: bool,
) -> SimulatorStatus {
    if !tool_available {
        return SimulatorStatus::ToolMissing;
    }
    if device_types.iter().any(|dt| target.matches_device_type(dt)) {
        SimulatorStatus::Ready
    } else {
        SimulatorStatus::Unsupported
    }
}

fn project_device_types() -> Vec<String> {
    store::project_modules()
        .into_iter()
        .flat_map(|m| m.device_types)
        .collect()
}

fn simulator_menu_row(
    target: SimulatorTarget,
    status: SimulatorStatus,
    menu: ToolbarPopup,
) -> AnyElement {
    let label = tr(target.label_key());
    let (badge_key, tone, subtitle_key) = match status {
        SimulatorStatus::Ready => (
            "inline.simulator_ready",
            crate::icons::Tone::Success,
            "inline.simulators",
        ),
        SimulatorStatus::ToolMissing => (
            "inline.simulator_missing",
            crate::icons::Tone::Warning,
            "inline.simulator_missing_hint",
        ),
        SimulatorStatus::Unsupported => (
            "inline.simulator_unsupported",
            crate::icons::Tone::Neutral,
            "inline.simulator_unsupported_hint",
        ),
    };
    let ready = status == SimulatorStatus::Ready;
    nsh_base::button()
        .test_id(&format!("toolbar.simulator.row-{}", target.id()))
        .focusable(true)
        .accessibility_label(label)
        .min_h(px(38.))
        .py_1()
        .w_full()
        .px_2()
        .flex_row()
        .items_center()
        .gap_2()
        .rounded(px(4.))
        .cursor_pointer()
        .opacity(if ready { 1. } else { 0.78 })
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .on_press(move || {
            menu.dispatch(move || {
                if ready {
                    store::open_previewer();
                } else {
                    store::set_status_custom(tr(subtitle_key)());
                }
            })
        })
        .child(view().w(px(14.)))
        .child(lucide_icon(target.icon(), 15., move || color(tone.color())))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .flex_col()
                .child(
                    text(label)
                        .w_full()
                        .truncate()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(|| theme().popover_foreground),
                )
                .child(
                    text(tr(subtitle_key))
                        .w_full()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(badge_pill(tr(badge_key), move || tone.color()))
        .into_element()
}

fn harmony_devices(max_width: impl Fn() -> Points + Copy + 'static) -> impl IntoElement {
    let menu = ToolbarPopup::new();
    let shown = menu.shown;
    effect(move || {
        if shown.get() {
            untracked(|| {
                if store::emulator::instances().is_empty() && !store::emulator::busy() {
                    store::emulator::refresh(false);
                }
            });
        }
    });
    let devices = computed(store::devices);
    let has_online = computed(move || {
        devices
            .get()
            .iter()
            .any(|d| d.state == open_deveco_core::DeviceState::Online)
    });
    let active_icon = move || {
        if store::run_targets().len() > 1 {
            return Lucide::MonitorSmartphone;
        }
        let target = store::selected_device_id();
        devices
            .get()
            .into_iter()
            .find(|d| Some(&d.id) == target.as_ref())
            .map(|d| device_form_icon(&d.name, &d.id, None))
            .unwrap_or(Lucide::Smartphone)
    };
    menu.surface()
        .trigger(toolbar_selector(
            "toolbar.device",
            max_width,
            store::device_summary_tooltip,
            view()
                .relative()
                .size(px(16.))
                .flex_shrink_0()
                .child(lucide_icon(active_icon, 16., || {
                    color(theme().sidebar_foreground)
                }))
                .child(when(
                    move || has_online.get(),
                    || {
                        view()
                            .absolute()
                            .right_0()
                            .bottom_0()
                            .size(px(6.))
                            .rounded_full()
                            .border_1()
                            .border_color(|| theme().sidebar)
                            .bg(crate::theme::success)
                    },
                )),
            store::device_summary,
        ))
        .child(when(
            move || menu.shown.get(),
            move || {
                let content = view()
                    .w_full()
                    .flex_shrink_0()
                    .p_1()
                    .flex_col()
                    .gap_0p5()
                    .child(dynamic(move || {
                        use open_deveco_core::DeviceState;
                        let all = devices.get();
                        let targets = store::run_targets();
                        let online_devs: Vec<_> = all
                            .iter()
                            .filter(|d| d.state == DeviceState::Online)
                            .collect();

                        let mut items = Vec::new();
                        let platforms = store::device_platforms();
                        let versions = store::device_versions();
                        let unknown_version = nsh_core::t!("inline.version_unknown");
                        let (openharmony_devs, harmonyos_devs, unknown_devs) =
                            store::group_online_devices(&online_devs, &platforms);
                        let empty_row = |key: &'static str| -> AnyElement {
                            view()
                                .min_h(px(30.))
                                .py_1()
                                .px_2()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(lucide_icon(Lucide::Unplug, 14., || {
                                    color(theme().muted_foreground)
                                }))
                                .child(
                                    text(tr(key))
                                        .text_size(px(12.))
                                        .text_color(|| theme().muted_foreground),
                                )
                                .into_element()
                        };
                        let online_row = |device: &open_deveco_core::DeviceInfo| -> AnyElement {
                            let id = device.id.clone();
                            let selected = targets.contains(&id);
                            let title = if device.name.is_empty() {
                                id.clone()
                            } else {
                                device.name.clone()
                            };
                            let version_text =
                                store::format_device_version(versions.get(&id), &unknown_version);
                            let subtitle =
                                store::format_device_subtitle(&id, &title, &version_text);
                            let full_label = format!("{title} · {subtitle}");
                            let icon = device_form_icon(&device.name, &device.id, None);
                            let tooltip_label: SharedString = full_label.clone().into();
                            nsh_base::button()
                                .accessibility_label(full_label)
                                .tooltip(hint_tooltip(move || tooltip_label.clone()))
                                .on_press(move || {
                                    menu.dispatch(|| store::select_device(id.clone()))
                                })
                                .min_h(px(38.))
                                .py_1()
                                .w_full()
                                .px_2()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .rounded(px(4.))
                                .cursor_pointer()
                                .bg(move || item_background(selected, false))
                                .hover(move |s| s.bg(move || item_background(selected, true)))
                                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                                .child(view().w(px(14.)).items_center().child(when(
                                    move || selected,
                                    || lucide_icon(Lucide::Check, 13.5, || color(theme().ring)),
                                )))
                                .child(lucide_icon(icon, 15., || {
                                    color(crate::icons::Tone::Success.color())
                                }))
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .flex_col()
                                        .child(
                                            text(title)
                                                .w_full()
                                                .truncate()
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(|| theme().popover_foreground),
                                        )
                                        .child(
                                            text(subtitle)
                                                .w_full()
                                                .truncate()
                                                .text_size(px(11.))
                                                .text_color(|| theme().muted_foreground),
                                        ),
                                )
                                .child(badge_pill(
                                    tr("panels.device_online"),
                                    crate::theme::success,
                                ))
                                .into_element()
                        };

                        items.push(
                            project_menu_heading("inline.openharmony_devices").into_element(),
                        );
                        if openharmony_devs.is_empty() {
                            items.push(empty_row("inline.no_openharmony_device"));
                        } else {
                            for device in openharmony_devs {
                                items.push(online_row(device));
                            }
                        }

                        items.push(project_menu_heading("inline.harmonyos_devices").into_element());
                        if harmonyos_devs.is_empty() {
                            items.push(empty_row("inline.no_harmonyos_device"));
                        } else {
                            for device in harmonyos_devs {
                                items.push(online_row(device));
                            }
                        }

                        if !unknown_devs.is_empty() {
                            items.push(
                                project_menu_heading("inline.unknown_platform_devices")
                                    .into_element(),
                            );
                            for device in unknown_devs {
                                items.push(online_row(device));
                            }
                        }

                        let history_devs = store::device_history();
                        let unavailable_devs: Vec<_> = all
                            .iter()
                            .filter(|d| d.state != DeviceState::Online)
                            .cloned()
                            .collect();
                        let offline_history: Vec<_> = history_devs
                            .into_iter()
                            .filter(|h| !all.iter().any(|d| d.id == h.id))
                            .collect();
                        let has_unavailable =
                            !unavailable_devs.is_empty() || !offline_history.is_empty();

                        if has_unavailable {
                            let has_history = !offline_history.is_empty();
                            items.push(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(project_menu_heading("inline.unavailable"))
                                    .child(when(
                                        move || has_history,
                                        || {
                                            inline_mini_button(
                                                Lucide::Trash,
                                                || theme().muted_foreground,
                                                tr("inline.clear_history"),
                                                || false,
                                                store::clear_device_history,
                                            )
                                            .test_id("toolbar.device.clear-history")
                                        },
                                    ))
                                    .into_element(),
                            );
                            for device in unavailable_devs {
                                let label = store::device_label(&device.name, &device.id);
                                let icon = device_form_icon(&device.name, &device.id, None);
                                let (badge, tone) = match device.state {
                                    DeviceState::Unauthorized => {
                                        ("panels.device_unauthorized", crate::icons::Tone::Warning)
                                    }
                                    _ => ("panels.device_offline", crate::icons::Tone::Neutral),
                                };
                                items.push(
                                    view()
                                        .min_h(px(30.))
                                        .py_1()
                                        .w_full()
                                        .px_2()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .rounded(px(4.))
                                        .opacity(0.65)
                                        .child(view().w(px(14.)))
                                        .child(lucide_icon(icon, 14., move || color(tone.color())))
                                        .child(
                                            text(label)
                                                .flex_1()
                                                .min_w(px(0.))
                                                .truncate()
                                                .text_size(px(12.))
                                                .text_color(|| theme().muted_foreground),
                                        )
                                        .child(badge_pill(tr(badge), move || tone.color()))
                                        .into_element(),
                                );
                            }
                            for device in offline_history {
                                let label = store::device_label(&device.name, &device.id);
                                let icon = device_form_icon(&device.name, &device.id, None);
                                let id = device.id.clone();
                                let remove_id = id.clone();
                                items.push(
                                    view()
                                        .test_id(&format!("toolbar.device.history-{id}"))
                                        .h(px(30.))
                                        .w_full()
                                        .px_2()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .rounded(px(4.))
                                        .opacity(0.65)
                                        .child(view().w(px(14.)))
                                        .child(lucide_icon(icon, 14., || {
                                            color(crate::icons::Tone::Neutral.color())
                                        }))
                                        .child(
                                            text(label)
                                                .flex_1()
                                                .min_w(px(0.))
                                                .truncate()
                                                .text_size(px(12.))
                                                .text_color(|| theme().muted_foreground),
                                        )
                                        .child(badge_pill(tr("panels.device_offline"), || {
                                            crate::icons::Tone::Neutral.color()
                                        }))
                                        .child(
                                            inline_mini_button(
                                                Lucide::X,
                                                || theme().muted_foreground,
                                                tr("inline.remove_history"),
                                                || false,
                                                move || {
                                                    store::remove_device_history(&remove_id);
                                                },
                                            )
                                            .test_id(&format!("toolbar.device.remove-{id}")),
                                        )
                                        .into_element(),
                                );
                            }
                        }

                        let emulators = store::emulator::instances();
                        let available: Vec<_> = emulators
                            .iter()
                            .filter(|e| {
                                matches!(e.status, EmulatorStatus::Stopped | EmulatorStatus::Error)
                            })
                            .cloned()
                            .collect();
                        let live: Vec<_> = emulators
                            .into_iter()
                            .filter(|e| {
                                !matches!(e.status, EmulatorStatus::Stopped | EmulatorStatus::Error)
                            })
                            .collect();
                        if !available.is_empty() {
                            items.push(menu_divider().into_element());
                            items.push(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(project_menu_heading("inline.available_devices"))
                                    .child(
                                        text(tr("inline.emulators"))
                                            .px_2()
                                            .text_size(px(11.))
                                            .text_color(|| theme().muted_foreground),
                                    )
                                    .into_element(),
                            );
                            for emulator in available {
                                items.push(emulator_menu_row(emulator, menu, true));
                            }
                        }
                        if !live.is_empty() {
                            items.push(menu_divider().into_element());
                            items.push(project_menu_heading("inline.emulators").into_element());
                            for emulator in live {
                                items.push(emulator_menu_row(emulator, menu, false));
                            }
                        }
                        let toolchain = store::current_toolchain();
                        let device_types = project_device_types();
                        items.push(menu_divider().into_element());
                        items.push(project_menu_heading("inline.simulators").into_element());
                        for target in SimulatorTarget::ALL {
                            let status = simulator_target_status(
                                target,
                                &device_types,
                                simulator_tool_available(target, &toolchain),
                            );
                            items.push(simulator_menu_row(target, status, menu));
                        }
                        items
                    }))
                    .child(menu_divider())
                    .child(project_menu_heading("device_tools.previewer_group"))
                    .child(
                        popup_command_action(
                            store::RightPanelTab::Previewer.icon(),
                            "menu.open_previewer",
                            || false,
                            menu,
                            store::trigger_preview,
                        )
                        .test_id("toolbar.device.previewer"),
                    )
                    .child(menu_divider())
                    .child(project_menu_heading("device_tools.actions"))
                    .child(popup_row_action(
                        store::BottomTab::ScreenMirroring.icon(),
                        || theme().muted_foreground,
                        tr("device_tools.mirror"),
                        None,
                        || false,
                        menu,
                        crate::windows::device::open_mirror,
                    ))
                    .child(popup_row_action(
                        store::RightPanelTab::DeviceFiles.icon(),
                        || theme().muted_foreground,
                        tr("device_tools.files"),
                        None,
                        || false,
                        menu,
                        crate::windows::device::open_files,
                    ))
                    .child(popup_row_action(
                        Lucide::RefreshCw,
                        || theme().muted_foreground,
                        tr("panels.refresh_devices"),
                        None,
                        store::devices_refreshing,
                        menu,
                        store::refresh_devices,
                    ))
                    .child(menu_divider())
                    .child(popup_command_action(
                        crate::icons::DEVICE_MANAGER_ICON,
                        "menu.open_device_manager",
                        || false,
                        menu,
                        crate::windows::device::open_local_manager,
                    ))
                    .child(popup_row_action(
                        Lucide::MonitorSmartphone,
                        || theme().muted_foreground,
                        tr("debugger.multiple"),
                        None,
                        || false,
                        menu,
                        crate::windows::debug_targets::devices,
                    ))
                    .child(popup_row_action(
                        Lucide::Wifi,
                        || theme().muted_foreground,
                        tr("wireless.title"),
                        None,
                        || false,
                        menu,
                        crate::windows::wireless::open,
                    ))
                    .child(menu_divider())
                    .child(popup_row_action(
                        Lucide::Wrench,
                        || theme().muted_foreground,
                        tr("device_tools.troubleshoot"),
                        None,
                        || false,
                        menu,
                        crate::windows::troubleshoot::open,
                    ));
                menu.actions("toolbar.device.actions", 332., content)
            },
        ))
}

fn native_actions() -> AnyElement {
    dynamic(|| {
        let projects = store::native::projects();
        let mut items = Vec::new();
        if !projects.is_empty() {
            items.push(menu_divider().into_element());
        }
        for project in projects {
            let mut entries: Vec<_> = project
                .actions()
                .map(|(action, key)| {
                    let target = project.clone();
                    icon_menu_action(Some(Lucide::Hammer), tr(key), None, move || {
                        store::native::start(&target, action)
                    })
                    .disabled(store::build_busy)
                    .into_element()
                })
                .collect();
            if project.language == open_deveco_core::LanguageId::Cpp {
                let target = project.clone();
                entries.insert(
                    0,
                    icon_menu_action(
                        Some(Lucide::RefreshCw),
                        tr("cpp.refresh"),
                        None,
                        move || store::native::refresh(&target),
                    )
                    .disabled(store::build_busy)
                    .into_element(),
                );
            }
            items.push(
                context_submenu(Some(Lucide::Hammer), project.label.clone(), entries)
                    .into_element(),
            );
        }
        items
    })
}

fn inline_deploy_button(
    icon: Lucide,
    key: &'static str,
    disabled_reason: impl Fn() -> Option<&'static str> + Copy + 'static,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    inline_mini_button(
        icon,
        move || {
            if disabled() {
                theme().muted_foreground
            } else {
                crate::icons::Tone::Success.color()
            }
        },
        move || deploy_action_tooltip(key, || deploy_action_label(key), disabled_reason),
        disabled,
        on_press,
    )
}

#[cfg(test)]
pub(crate) fn test_run_controls() -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .child(module_config_menu(|| px(140.)))
        .child(toolbar::run_actions())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ConfigRowSlot {
    Select,
    Run,
    Debug,
    More,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum KeyboardEntry {
    ActiveOrFirst,
    Last,
}

#[derive(Clone, Copy)]
struct ConfigRowEntry {
    config_index: usize,
    active: bool,
    target: BuildTarget,
    row_ref: ElementRef,
    select_ref: ElementRef,
    run_ref: ElementRef,
    debug_ref: ElementRef,
    more_ref: ElementRef,
}

impl ConfigRowEntry {
    fn from_summary(cfg: &profiles::ConfigSummary) -> Self {
        Self {
            config_index: cfg.index,
            active: cfg.active,
            target: cfg.target,
            row_ref: element_ref(),
            select_ref: element_ref(),
            run_ref: element_ref(),
            debug_ref: element_ref(),
            more_ref: element_ref(),
        }
    }

    fn slot_ref(self, slot: ConfigRowSlot) -> ElementRef {
        match slot {
            ConfigRowSlot::Select => self.select_ref,
            ConfigRowSlot::Run => self.run_ref,
            ConfigRowSlot::Debug => self.debug_ref,
            ConfigRowSlot::More => self.more_ref,
        }
    }
}

fn row_slot_enabled(target: BuildTarget, slot: ConfigRowSlot) -> bool {
    match slot {
        ConfigRowSlot::Select | ConfigRowSlot::More => true,
        ConfigRowSlot::Run => {
            !store::run_output::conflicting_busy() && store::arkui_x::target_allows_run(target)
        }
        ConfigRowSlot::Debug => {
            store::debug_sessions::can_launch() && store::arkui_x::target_allows_debug(target)
        }
    }
}

fn next_row_slot(
    target: BuildTarget,
    current: ConfigRowSlot,
    forward: bool,
) -> Option<ConfigRowSlot> {
    const SLOTS: [ConfigRowSlot; 4] = [
        ConfigRowSlot::Select,
        ConfigRowSlot::Run,
        ConfigRowSlot::Debug,
        ConfigRowSlot::More,
    ];
    let pos = SLOTS.iter().position(|&slot| slot == current)?;
    if forward {
        SLOTS[pos + 1..]
            .iter()
            .copied()
            .find(|&slot| row_slot_enabled(target, slot))
    } else {
        SLOTS[..pos]
            .iter()
            .rev()
            .copied()
            .find(|&slot| row_slot_enabled(target, slot))
    }
}

#[derive(Clone, Copy)]
struct ConfigMenuNav {
    menu: ToolbarPopup,
    rows: Stored<Vec<ConfigRowEntry>>,
    focused: Signal<Option<(usize, ConfigRowSlot)>>,
    open_more: Signal<Option<usize>>,
    submenu_keyboard_open: Signal<Option<usize>>,
    pending_entry: Signal<Option<KeyboardEntry>>,
    footer_focused: Signal<bool>,
}

impl ConfigMenuNav {
    fn new(menu: ToolbarPopup) -> Self {
        Self {
            menu,
            rows: stored(Vec::new()),
            focused: signal(None),
            open_more: signal(None),
            submenu_keyboard_open: signal(None),
            pending_entry: signal(None),
            footer_focused: signal(false),
        }
    }

    fn reset(self) {
        self.focused.set(None);
        self.open_more.set(None);
        self.submenu_keyboard_open.set(None);
        self.pending_entry.set(None);
        self.footer_focused.set(false);
    }

    fn open_from_keyboard(self, entry: KeyboardEntry) {
        self.pending_entry.set(Some(entry));
        self.menu.shown.set(true);
    }

    fn apply_pending_entry(self) {
        let Some(entry) = self.pending_entry.get_untracked() else {
            return;
        };
        let target = self.rows.with(|rows| {
            if rows.is_empty() {
                None
            } else {
                Some(match entry {
                    KeyboardEntry::ActiveOrFirst => {
                        rows.iter().position(|row| row.active).unwrap_or(0)
                    }
                    KeyboardEntry::Last => rows.len() - 1,
                })
            }
        });
        let Some(pos) = target else {
            return;
        };
        self.pending_entry.set(None);
        self.focus_row_slot(pos, ConfigRowSlot::Select);
    }

    fn focus_row_slot(self, pos: usize, slot: ConfigRowSlot) {
        let row = self.rows.with(|rows| rows.get(pos).copied());
        let Some(row) = row else {
            return;
        };
        if !row_slot_enabled(row.target, slot) {
            return;
        }
        self.focused.set(Some((row.config_index, slot)));
        row.row_ref.reveal(Default::default());
        row.slot_ref(slot).focus();
    }

    fn move_vertical(self, forward: Option<bool>, edge_first: bool) {
        let (len, current_pos) = self.rows.with(|rows| {
            let pos = self
                .focused
                .get_untracked()
                .and_then(|(idx, _)| rows.iter().position(|row| row.config_index == idx));
            (rows.len(), pos)
        });
        if len == 0 {
            return;
        }
        let next_pos = match forward {
            Some(true) => current_pos.map_or(0, |p| (p + 1) % len),
            Some(false) => current_pos.map_or(len - 1, |p| (p + len - 1) % len),
            None => {
                if edge_first {
                    0
                } else {
                    len - 1
                }
            }
        };
        self.focus_row_slot(next_pos, ConfigRowSlot::Select);
    }

    fn move_horizontal(self, forward: bool) {
        let Some((idx, slot)) = self.focused.get_untracked() else {
            return;
        };
        let row = self.rows.with(|rows| {
            rows.iter()
                .enumerate()
                .find(|(_, entry)| entry.config_index == idx)
                .map(|(pos, entry)| (pos, *entry))
        });
        let Some((pos, entry)) = row else {
            return;
        };
        if forward && slot == ConfigRowSlot::More {
            self.open_submenu_from_keyboard(idx);
            return;
        }
        if let Some(next_slot) = next_row_slot(entry.target, slot, forward) {
            self.focus_row_slot(pos, next_slot);
        }
    }

    fn open_submenu_from_keyboard(self, idx: usize) {
        self.submenu_keyboard_open.set(Some(idx));
        self.open_more.set(Some(idx));
    }

    fn toggle_submenu_from_press(self, idx: usize, from_keyboard: bool) {
        if self.open_more.get_untracked() == Some(idx) {
            self.close_submenu_to_trigger(idx);
            return;
        }
        self.submenu_keyboard_open.set(from_keyboard.then_some(idx));
        self.open_more.set(Some(idx));
    }

    fn close_submenu_to_trigger(self, idx: usize) {
        let return_ref = self.rows.with(|rows| {
            rows.iter()
                .find(|entry| entry.config_index == idx)
                .map(|entry| entry.more_ref)
        });
        self.submenu_keyboard_open.set(None);
        if self.open_more.get_untracked() == Some(idx) {
            self.open_more.set(None);
        }
        self.focused.set(Some((idx, ConfigRowSlot::More)));
        if let Some(more_ref) = return_ref {
            more_ref.focus();
        }
    }

    fn is_row_focused(self, idx: usize) -> bool {
        self.focused.get().is_some_and(|(row, _)| row == idx) || self.open_more.get() == Some(idx)
    }

    fn bind_config_slot_ref(
        self,
        slot_ref: ElementRef,
        idx: usize,
        slot: ConfigRowSlot,
        row_ref: ElementRef,
    ) {
        slot_ref.on_focus_in(move || {
            self.focused.set(Some((idx, slot)));
            row_ref.reveal(Default::default());
        });
        slot_ref.on_focus_out(move || {
            if self.focused.get_untracked() == Some((idx, slot)) {
                self.focused.set(None);
            }
        });
    }
}

fn submenu_action_button(
    id: String,
    icon: Lucide,
    tint: impl Fn() -> AdaptiveColor + Copy + 'static,
    label: impl IntoReactive<SharedString>,
    detail: Option<Memo<Option<&'static str>>>,
    disabled: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    let label = label.into_reactive();
    let label_for_a11y = label.clone();
    let has_detail = move || detail.and_then(|d| d.get()).is_some();
    crate::controls::button()
        .test_id(&id)
        .accessibility_label(move || Some(label_for_a11y.get()))
        .disabled(disabled)
        .on_press(on_press)
        .min_h(px(26.))
        .w_full()
        .py_1()
        .px_2()
        .flex_row()
        .items_center()
        .gap_2()
        .rounded(px(4.))
        .cursor_pointer()
        .style_when(disabled, |s| s.opacity(0.45))
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| {
            s.bg(|| theme().accent)
                .outline(px(2.))
                .outline_color(|| theme().ring)
        })
        .child(
            view()
                .w(px(15.))
                .h(px(15.))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .child(lucide_icon(icon, 13., move || color(tint()))),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .flex_col()
                .child(
                    text(label)
                        .text_size(px(12.5))
                        .line_height(LineHeight::Normal)
                        .text_color(|| theme().popover_foreground),
                )
                .child(when(has_detail, move || {
                    text(move || {
                        detail
                            .and_then(|d| d.get())
                            .map(|key| SharedString::from(nsh_core::t!(key)))
                            .unwrap_or_default()
                    })
                    .text_size(px(11.))
                    .line_height(LineHeight::Normal)
                    .text_color(|| theme().muted_foreground)
                })),
        )
}

fn row_more_menu(
    nav: ConfigMenuNav,
    idx: usize,
    name: String,
    pinned: bool,
    row_ref: ElementRef,
    more_ref: ElementRef,
) -> impl IntoElement {
    let header_name = SharedString::from(name.clone());
    let edit_name = name.clone();
    let pin_name = name.clone();
    let reason_name = name.clone();
    let can_name = name.clone();
    let delete_name = name;
    let menu = nav.menu;
    let open = move || nav.open_more.get() == Some(idx);

    nav.bind_config_slot_ref(more_ref, idx, ConfigRowSlot::More, row_ref);

    view()
        .child(
            view()
                .test_id(&format!("toolbar.more-config.{idx}"))
                .element_ref(&more_ref)
                .accessible(true)
                .focusable(true)
                .role(nsh_core::AccessibilityRole::Button)
                .label(tr("toolbar.more_actions"))
                .size(px(22.))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .cursor_pointer()
                .on_press(move |event: &nsh_core::PressEvent| {
                    nav.toggle_submenu_from_press(idx, event.clicks == 0);
                })
                .hover(|s| s.bg(|| theme().sidebar_primary))
                .focus_visible(|s| {
                    s.bg(|| theme().sidebar_primary)
                        .outline(px(2.))
                        .outline_color(|| theme().ring)
                })
                .tooltip(hint_tooltip(tr("toolbar.more_actions")))
                .child(lucide_icon(Lucide::EllipsisVertical, 13., || {
                    color(theme().muted_foreground)
                })),
        )
        .child(when(open, move || {
            let edit_ref = element_ref();
            let pin_ref = element_ref();
            let delete_ref = element_ref();
            let sub_focused = signal(None::<usize>);
            let reason_lookup = reason_name.clone();
            let can_lookup = can_name.clone();
            let delete_reason =
                computed(move || profiles::config_delete_disabled_reason(idx, &reason_lookup));
            let delete_disabled_memo = computed(move || {
                delete_reason.get().is_some() || !profiles::can_delete_config(idx, &can_lookup)
            });
            let delete_disabled = move || delete_disabled_memo.get();

            if nav.submenu_keyboard_open.get_untracked() == Some(idx) {
                nav.submenu_keyboard_open.set(None);
                crate::projects::after_render(move || edit_ref.focus());
            }

            let step_submenu = move |forward: Option<bool>, edge_first: bool| {
                let candidates = [
                    (0usize, edit_ref, true),
                    (1usize, pin_ref, true),
                    (2usize, delete_ref, !delete_disabled()),
                ];
                let enabled: Vec<(usize, ElementRef)> = candidates
                    .into_iter()
                    .filter(|(_, _, ok)| *ok)
                    .map(|(slot, elem, _)| (slot, elem))
                    .collect();
                if enabled.is_empty() {
                    return;
                }
                let current = sub_focused
                    .get_untracked()
                    .and_then(|slot| enabled.iter().position(|(s, _)| *s == slot));
                let next_idx = match forward {
                    Some(true) => current.map_or(0, |p| (p + 1) % enabled.len()),
                    Some(false) => current.map_or(enabled.len() - 1, |p| {
                        (p + enabled.len() - 1) % enabled.len()
                    }),
                    None => {
                        if edge_first {
                            0
                        } else {
                            enabled.len() - 1
                        }
                    }
                };
                enabled[next_idx].1.focus();
            };

            effect(move || {
                if nav.open_more.get() != Some(idx) {
                    return;
                }
                for (key, forward, edge_first) in [
                    ("down", Some(true), true),
                    ("up", Some(false), false),
                    ("home", None, true),
                    ("end", None, false),
                ] {
                    nsh_core::element::on_key_with(
                        key,
                        nsh_core::element::KeyOptions {
                            when: nsh_core::keymap::When::NotEditing,
                            repeat: matches!(key, "up" | "down"),
                            ..Default::default()
                        },
                        move |_| step_submenu(forward, edge_first),
                    );
                }
                nsh_core::element::on_key_with(
                    "left",
                    nsh_core::element::KeyOptions {
                        when: nsh_core::keymap::When::NotEditing,
                        repeat: false,
                        ..Default::default()
                    },
                    move |_| nav.close_submenu_to_trigger(idx),
                );
            });

            let edit_target = edit_name.clone();
            let pin_target = pin_name.clone();
            let delete_target = delete_name.clone();

            for (slot, slot_ref) in [(0usize, edit_ref), (1usize, pin_ref), (2usize, delete_ref)] {
                slot_ref.on_focus_in(move || sub_focused.set(Some(slot)));
                slot_ref.on_focus_out(move || {
                    if sub_focused.get_untracked() == Some(slot) {
                        sub_focused.set(None);
                    }
                });
            }

            nsh_core::element::overlay()
                .anchor_content(&more_ref)
                .placement(Placement::Bottom)
                .align(Align::Start)
                .offset(px(3.))
                .margin(px(6.))
                .role(nsh_core::AccessibilityRole::Menu)
                .p_1()
                .min_w(px(196.))
                .rounded(|| theme().radius)
                .bg(|| theme().popover)
                .border_1()
                .border_color(|| theme().border)
                .shadow_md()
                .flex_col()
                .gap_0p5()
                .on_cancel(move || nav.close_submenu_to_trigger(idx))
                .on_press_outside(move |_: &Point<Points>| {
                    if nav.open_more.get_untracked() == Some(idx) {
                        nav.open_more.set(None);
                        nav.submenu_keyboard_open.set(None);
                    }
                })
                .child(toolbar::config_menu_section_header(header_name.clone()))
                .child(
                    submenu_action_button(
                        format!("toolbar.edit-config.{idx}"),
                        Lucide::Pencil,
                        || theme().muted_foreground,
                        tr("run_config.edit_active"),
                        None,
                        || false,
                        move || {
                            nav.open_more.set(None);
                            menu.dispatch(|| profiles::edit_config_named(idx, &edit_target));
                        },
                    )
                    .element_ref(&edit_ref),
                )
                .child(
                    submenu_action_button(
                        format!("toolbar.pin-config.{idx}"),
                        if pinned { Lucide::PinOff } else { Lucide::Pin },
                        || theme().muted_foreground,
                        tr(if pinned {
                            "run_config.unpin"
                        } else {
                            "run_config.pin"
                        }),
                        None,
                        || false,
                        move || {
                            nav.open_more.set(None);
                            menu.dispatch(|| profiles::toggle_pin_config(idx, &pin_target));
                        },
                    )
                    .element_ref(&pin_ref),
                )
                .child(
                    submenu_action_button(
                        format!("toolbar.delete-config.{idx}"),
                        Lucide::Trash,
                        move || {
                            if delete_disabled() {
                                theme().muted_foreground
                            } else {
                                theme().destructive
                            }
                        },
                        tr("run_config.delete"),
                        Some(delete_reason),
                        delete_disabled,
                        move || {
                            nav.open_more.set(None);
                            menu.dispatch(|| profiles::request_delete_config(idx, &delete_target));
                        },
                    )
                    .element_ref(&delete_ref),
                )
        }))
}

fn config_menu_row(
    nav: ConfigMenuNav,
    cfg: profiles::ConfigSummary,
    entry: ConfigRowEntry,
) -> View {
    let menu = nav.menu;
    let idx = cfg.index;
    let active = cfg.active;
    let pinned = cfg.pinned;
    let kind_icon = if matches!(cfg.target, BuildTarget::Har | BuildTarget::Hsp) {
        (Lucide::Package, crate::icons::Tone::Data)
    } else {
        (Lucide::AppWindow, crate::icons::Tone::Code)
    };
    let subtitle = format!(
        "{} · {} · {}",
        cfg.product_name,
        cfg.build_mode.as_str(),
        cfg.target.as_str().to_uppercase()
    );
    let name_row = view().w_full().flex_row().items_center().gap_1().child(
        text(cfg.name.clone())
            .min_w(px(0.))
            .truncate()
            .text_size(px(12.5))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(|| theme().popover_foreground),
    );
    let name_row = if pinned {
        name_row.child(
            view()
                .test_id(&format!("toolbar.pinned-config.{idx}"))
                .accessible(true)
                .label(tr("run_config.pinned"))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .tooltip(hint_tooltip(tr("run_config.pinned")))
                .child(lucide_icon(Lucide::Pin, 11.5, || color(theme().ring))),
        )
    } else {
        name_row
    };
    nav.bind_config_slot_ref(entry.select_ref, idx, ConfigRowSlot::Select, entry.row_ref);
    nav.bind_config_slot_ref(entry.run_ref, idx, ConfigRowSlot::Run, entry.row_ref);
    nav.bind_config_slot_ref(entry.debug_ref, idx, ConfigRowSlot::Debug, entry.row_ref);

    let select_button = crate::controls::button()
        .test_id(&format!("toolbar.select-config.{idx}"))
        .element_ref(&entry.select_ref)
        .flex_1()
        .min_w(px(0.))
        .h_full()
        .rounded(px(4.))
        .flex_row()
        .items_center()
        .justify_start()
        .gap_2()
        .cursor_pointer()
        .on_press(move || {
            menu.dispatch(|| profiles::choose(idx));
        })
        .child(view().w(px(14.)).items_center().child(when(
            move || active,
            move || {
                view()
                    .test_id(&format!("toolbar.active-config.{idx}"))
                    .child(lucide_icon(Lucide::Check, 13.5, || color(theme().ring)))
            },
        )))
        .child(lucide_icon(kind_icon.0, 14.5, move || {
            color(kind_icon.1.color())
        }))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .flex_col()
                .child(name_row)
                .child(
                    text(subtitle)
                        .w_full()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                ),
        );
    let run_button = {
        let row_target = cfg.target;
        let run_reason = move || store::arkui_x::run_disabled_reason(row_target);
        let run_disabled = move || {
            store::run_output::conflicting_busy() || !store::arkui_x::target_allows_run(row_target)
        };
        inline_deploy_button(
            Lucide::Play,
            "toolbar.run",
            run_reason,
            run_disabled,
            move || {
                menu.dispatch(|| store::run_config(idx));
            },
        )
        .test_id(&format!("toolbar.run-config.{idx}"))
        .element_ref(&entry.run_ref)
    };
    let debug_button = {
        let debug_reason = move || profiles::debug_disabled_reason(idx);
        let debug_disabled = move || !profiles::can_debug_config(idx);
        inline_deploy_button(
            Lucide::Bug,
            "toolbar.debug",
            debug_reason,
            debug_disabled,
            move || {
                menu.dispatch(|| store::debug_config(idx));
            },
        )
        .test_id(&format!("toolbar.debug-config.{idx}"))
        .element_ref(&entry.debug_ref)
    };

    view()
        .test_id(&format!("toolbar.row-config.{idx}"))
        .element_ref(&entry.row_ref)
        .h(px(36.))
        .w_full()
        .px_1p5()
        .flex_row()
        .items_center()
        .gap_1()
        .rounded(px(4.))
        .border_1()
        .border_color(move || {
            if nav.is_row_focused(idx) {
                theme().ring.opacity(0.65)
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .bg(move || item_background(active, nav.is_row_focused(idx)))
        .hover(move |s| s.bg(move || item_background(active, true)))
        .child(select_button)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_0p5()
                .child(run_button)
                .child(debug_button)
                .child(row_more_menu(
                    nav,
                    idx,
                    cfg.name,
                    pinned,
                    entry.row_ref,
                    entry.more_ref,
                )),
        )
}

fn module_config_menu(max_width: impl Fn() -> Points + Copy + 'static) -> impl IntoElement {
    let menu = ToolbarPopup::new();
    let nav = ConfigMenuNav::new(menu);
    let configs = computed(profiles::summaries);
    let trigger_focused = signal(false);
    let pointer_opening = stored(false);
    let trigger_icon = move || {
        if matches!(store::active_target(), BuildTarget::Har | BuildTarget::Hsp) {
            Lucide::Package
        } else {
            Lucide::AppWindow
        }
    };

    effect(move || {
        if !trigger_focused.get() || menu.shown.get() {
            return;
        }
        for (key, entry) in [
            ("down", KeyboardEntry::ActiveOrFirst),
            ("up", KeyboardEntry::Last),
        ] {
            nsh_core::element::on_key_with(
                key,
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::NotEditing,
                    repeat: false,
                    for_focus: true,
                    ..Default::default()
                },
                move |_| nav.open_from_keyboard(entry),
            );
        }
    });

    effect(move || {
        if !menu.shown.get() {
            nav.reset();
        }
    });

    effect(move || {
        if !menu.shown.get() || nav.open_more.get().is_some() {
            return;
        }
        for (key, forward, edge_first) in [
            ("down", Some(true), true),
            ("up", Some(false), false),
            ("home", None, true),
            ("end", None, false),
        ] {
            nsh_core::element::on_key_with(
                key,
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::NotEditing,
                    repeat: matches!(key, "up" | "down"),
                    ..Default::default()
                },
                move |_| {
                    if !nav.footer_focused.get_untracked() {
                        nav.move_vertical(forward, edge_first);
                    }
                },
            );
        }
        for (key, forward) in [("right", true), ("left", false)] {
            nsh_core::element::on_key_with(
                key,
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::NotEditing,
                    repeat: false,
                    ..Default::default()
                },
                move |_| nav.move_horizontal(forward),
            );
        }
    });

    menu.surface()
        .on_open_change(move |event: &nsh_base::PopoverEvent| {
            if let nsh_base::PopoverEvent::OpenChange(value, _) = event {
                let was_pointer = pointer_opening.replace(false);
                menu.shown.set(*value);
                if *value
                    && !was_pointer
                    && trigger_focused.get_untracked()
                    && nav.pending_entry.get_untracked().is_none()
                {
                    nav.pending_entry.set(Some(KeyboardEntry::ActiveOrFirst));
                } else if !*value {
                    nav.reset();
                }
            }
        })
        .on_open(move || nav.apply_pending_entry())
        .trigger(
            toolbar_selector(
                "toolbar.run_config",
                max_width,
                move || {
                    if !profiles::has_active() {
                        return tr("run_config.new")();
                    }
                    SharedString::from(format!(
                        "{}  ({})",
                        store::selected_module_label(),
                        profiles::summary()
                    ))
                },
                lucide_icon(trigger_icon, 14.5, || {
                    color(crate::icons::Tone::Code.color())
                }),
                store::selected_module_label,
            )
            .on_focus(move || trigger_focused.set(true))
            .on_blur(move || trigger_focused.set(false))
            .on_press_down(move |event: &nsh_core::PressEvent| {
                pointer_opening.replace(event.clicks > 0);
            }),
        )
        .child(when(
            move || menu.shown.get(),
            move || {
                let footer_ref = element_ref();
                footer_ref.on_focus_in(move || nav.footer_focused.set(true));
                footer_ref.on_focus_out(move || nav.footer_focused.set(false));

                let footer = view()
                    .element_ref(&footer_ref)
                    .w_full()
                    .flex_col()
                    .gap_0p5()
                    .child(menu_divider())
                    .child(project_menu_heading("run_config.quick_actions"))
                    .child(popup_command_action(
                        Lucide::ChartNoAxesColumn,
                        "testing.local_coverage",
                        || !store::testing::can_cover(),
                        menu,
                        store::testing::run_coverage,
                    ))
                    .child(popup_command_action(
                        Lucide::Play,
                        "debugger.launch",
                        || store::run_output::conflicting_busy() || store::debug_active(),
                        menu,
                        crate::windows::launch::open,
                    ))
                    .child(popup_command_action(
                        Lucide::Link,
                        "attach.menu",
                        || store::build_busy() || store::debug_active(),
                        menu,
                        crate::windows::attach::open,
                    ))
                    .child(popup_command_action(
                        Lucide::FileBox,
                        "debugger.dump",
                        || store::build_busy() || store::debug_active(),
                        menu,
                        crate::windows::debug_targets::core,
                    ))
                    .child(menu_divider())
                    .child(project_menu_heading("run_config.manage"))
                    .child(popup_command_action(
                        Lucide::SlidersHorizontal,
                        "run_config.edit",
                        || false,
                        menu,
                        profiles::open,
                    ))
                    .child(popup_row_action(
                        Lucide::Copy,
                        || theme().muted_foreground,
                        tr("run_config.copy"),
                        None,
                        || false,
                        menu,
                        store::duplicate_active,
                    ))
                    .child(dynamic(move || {
                        let projects = store::native::projects();
                        if projects.is_empty() {
                            return Vec::new();
                        }
                        let mut extra = vec![menu_divider().into_element()];
                        for project in projects {
                            extra.push(
                                text(project.label.clone())
                                    .px_2()
                                    .py_1()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(|| theme().muted_foreground)
                                    .into_element(),
                            );
                            if project.language == open_deveco_core::LanguageId::Cpp {
                                let target = project.clone();
                                extra.push(
                                    popup_row_action(
                                        Lucide::RefreshCw,
                                        || theme().muted_foreground,
                                        tr("cpp.refresh"),
                                        None,
                                        store::build_busy,
                                        menu,
                                        move || store::native::refresh(&target),
                                    )
                                    .into_element(),
                                );
                            }
                            for (action, key) in project.actions() {
                                let target = project.clone();
                                extra.push(
                                    popup_row_action(
                                        Lucide::Hammer,
                                        || theme().muted_foreground,
                                        tr(key),
                                        None,
                                        store::build_busy,
                                        menu,
                                        move || store::native::start(&target, action),
                                    )
                                    .into_element(),
                                );
                            }
                        }
                        extra
                    }));

                let content = view()
                    .w_full()
                    .flex_shrink_0()
                    .p_1()
                    .flex_col()
                    .gap_0p5()
                    .child(dynamic(move || {
                        let (pinned, others): (Vec<_>, Vec<_>) =
                            configs.get().into_iter().partition(|cfg| cfg.pinned);
                        let has_pinned = !pinned.is_empty();
                        let mut row_entries = Vec::with_capacity(pinned.len() + others.len());
                        let mut sections = Vec::new();
                        if has_pinned {
                            sections.push(
                                view()
                                    .test_id("toolbar.run_config.pinned")
                                    .child(project_menu_heading("run_config.pinned_group"))
                                    .into_element(),
                            );
                            for cfg in pinned {
                                let entry = ConfigRowEntry::from_summary(&cfg);
                                row_entries.push(entry);
                                sections.push(config_menu_row(nav, cfg, entry).into_element());
                            }
                            if !others.is_empty() {
                                sections.push(menu_divider().into_element());
                            }
                        }
                        if !others.is_empty() || !has_pinned {
                            sections.push(project_menu_heading("run_config.group").into_element());
                            for cfg in others {
                                let entry = ConfigRowEntry::from_summary(&cfg);
                                row_entries.push(entry);
                                sections.push(config_menu_row(nav, cfg, entry).into_element());
                            }
                        }
                        nav.rows.replace(row_entries);
                        if nav.pending_entry.get_untracked().is_some() {
                            crate::projects::after_render(move || nav.apply_pending_entry());
                        }
                        sections
                    }))
                    .child(footer);
                menu.actions("toolbar.run_config.actions", 304., content)
            },
        ))
}

fn status_bar_height() -> f32 {
    let base = crate::theme::display::status_bar_height();
    let scale = crate::controls::text_scale();
    if scale > 1.0 {
        base.max(12.0 * scale * 1.2 + 12.0)
    } else {
        base
    }
}

fn status_bar() -> impl IntoElement {
    let width = signal(px(0.));
    view()
        .test_id("workspace-footer")
        .h(move || px(crate::theme::display::status_bar_height().max(status_bar_height())))
        .w_full()
        .flex_shrink_0()
        .child(
            scroll()
                .horizontal()
                .size_full()
                .on_layout(move |b: &Bounds<Points>| width.set(b.size.width))
                .child(status_items(width)),
        )
}

fn status_items(width: Signal<Points>) -> impl IntoElement {
    let compact = move || width.get() < px(700.);
    let spacing = move || px(if compact() { 0. } else { 4. });
    view()
        .h(move || px(crate::theme::display::status_bar_height().max(status_bar_height())))
        .flex_shrink_0()
        .min_w(move || width.get())
        .px(move || px(crate::theme::display::status_bar_padding_x(compact())))
        .flex_row()
        .items_center()
        .justify_between()
        .gap(spacing)
        .bg(move || theme().sidebar)
        .border_t_1()
        .border_color(move || theme().border)
        .child(
            view()
                .test_id("status.messages")
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .gap(spacing)
                .child(when(
                    || {
                        crate::editor::status::widget_visible(
                            crate::editor::status::StatusWidget::Vcs,
                        ) && store::git_branch().is_some()
                    },
                    crate::plugins::vcs::status_menu,
                ))
                .child(tasks::trigger())
                .child(when(
                    store::loading::is_open,
                    crate::modals::loading::status_indicator,
                ))
                .child(when(store::git::annotated, || {
                    text(store::git::annotation)
                        .max_w(px(270.))
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground)
                }))
                .child(when(
                    || {
                        crate::editor::status::widget_visible(
                            crate::editor::status::StatusWidget::Problems,
                        )
                    },
                    || {
                        crate::controls::button()
                            .accessibility_label(tr("tabs.problems"))
                            .tooltip(hint_tooltip(tr("tabs.problems")))
                            .cursor_pointer()
                            .on_press(|| store::select_bottom_stripe_tab(BottomTab::Problems))
                            .min_h(px(18.0))
                            .py_0p5()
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
                                                color(crate::theme::warning())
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
                                                    color(crate::theme::warning())
                                                } else {
                                                    color(theme().muted_foreground)
                                                }
                                            }),
                                    ),
                            )
                    },
                ))
                .child(when(
                    move || store::sdk_notice().is_some(),
                    move || {
                        crate::controls::button()
                            .accessibility_label(tr("health.sdk_manager"))
                            .cursor_pointer()
                            .tooltip(hint_tooltip(|| store::sdk_notice().unwrap_or_default()))
                            .on_press(store::open_sdk_manager)
                            .min_h(px(18.0))
                            .py_0p5()
                            .px_1p5()
                            .flex_shrink_0()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .rounded(px(3.0))
                            .hover(|s| s.bg(move || theme().accent))
                            .child(lucide_icon(
                                Lucide::TriangleExclamationPoint,
                                11.5,
                                move || color(crate::theme::warning()),
                            ))
                            .child(when(
                                move || width.get() >= px(1000.),
                                || {
                                    text(move || store::sdk_notice().unwrap_or_default())
                                        .max_w(px(240.0))
                                        .truncate()
                                        .text_size(px(11.5))
                                        .line_height(LineHeight::Normal)
                                        .text_color(move || theme().foreground)
                                },
                            ))
                    },
                ))
                .child(crate::plugins::command_menu("statusBar"))
                .child(when(store::devices_refreshing, || {
                    spinner_icon(14., || color(theme().ring))
                }))
                .child(
                    view()
                        .max_w(move || px(((width.get().0 - 640.) * 0.44).clamp(22., 320.)))
                        .min_w(px(0.))
                        .overflow_hidden()
                        .tooltip(hint_tooltip(store::status_message))
                        .child(
                            text(store::status_message)
                                .test_id("workspace-status")
                                .truncate()
                                .text_size(px(11.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
        .child(
            view()
                .test_id("status.widgets")
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .gap(spacing)
                .child(when(
                    || {
                        crate::editor::status::widget_visible(
                            crate::editor::status::StatusWidget::PowerSave,
                        ) && store::power_save_mode()
                    },
                    crate::editor::status::power_save_indicator,
                ))
                .child(crate::maintenance::status())
                .child(
                    crate::controls::popup_menu()
                        .placement(Placement::Top)
                        .trigger(
                            view()
                                .test_id("status-locale")
                                .accessible(true)
                                .focusable(true)
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .px_1p5()
                                .min_h(px(22.))
                                .py_0p5()
                                .rounded(px(3.))
                                .cursor_pointer()
                                .hover(|s| s.bg(|| theme().accent))
                                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                                .tooltip(hint_tooltip(tr("menu.language")))
                                .child(when(
                                    move || !compact(),
                                    || {
                                        lucide_icon(Lucide::Globe, 12., || {
                                            color(theme().muted_foreground)
                                        })
                                    },
                                ))
                                .child(
                                    text(move || {
                                        SharedString::from(store::ui_language().short_code())
                                    })
                                    .text_size(px(12.)),
                                ),
                        )
                        .children(LanguageOption::ALL.into_iter().map(|lang| {
                            icon_menu_radio_action(
                                move || store::ui_language() == lang,
                                lang.native_name(),
                                move || store::set_ui_language(lang),
                            )
                        })),
                )
                .child(when(
                    || {
                        crate::editor::status::widget_visible(
                            crate::editor::status::StatusWidget::Lsp,
                        )
                    },
                    move || crate::editor::status::lsp_status_control(width),
                ))
                .child(crate::editor::status::controls())
                .child(when(
                    || {
                        crate::editor::status::widget_visible(
                            crate::editor::status::StatusWidget::Notifications,
                        )
                    },
                    crate::editor::status::notification_bell,
                ))
                .child(crate::editor::status::customize_menu()),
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
        crate::store::seed_plugin_editor();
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
        config.environment.os = Os::Windows;
        config.viewport = Size::new(px(1060.0), px(720.0));
        let mut app = Headless::start(config).expect("start settings");
        app.wait_for("主菜单")?;
        app.press("主菜单")?;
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
        app.press("外观与行为")?;
        app.press("日志")?;
        app.wait_for("日志文件记录等级")?;
        app.press("取消")?;
        app.wait_for_gone("id:settings-search", Duration::from_secs(1))
    }

    #[test]
    fn file_menu_opens_sdk_settings_page() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SettingsHarness>());
        config.environment.os = Os::Windows;
        config.viewport = Size::new(px(1060.0), px(720.0));
        let mut app = Headless::start(config).expect("start sdk settings");
        app.wait_for("主菜单")?;
        app.press("主菜单")?;
        app.wait_for("文件")?;
        app.press("文件")?;
        app.press("SDK 管理...")?;
        app.wait_for("SDK 来源与安装目录")?;
        app.wait_for("id:sdk-location")?;
        app.press("id:sdk-location-edit")?;
        app.wait_for("id:sdk-location-input")?;
        app.press("id:sdk-location-done")?;
        app.wait_for("id:sdk-location")?;
        app.wait_for("拉取在线清单")?;
        app.press("取消")?;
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
    fn profiler_shares_the_bottom_dock_and_keeps_the_previewer_open() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<DockHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("workspace");
        app.wait_for("预览器")?;
        app.press("预览器")?;
        app.wait_for("刷新预览")?;
        app.press("性能分析器")?;
        app.wait_for("id:profiler.create")?;
        app.wait_for("刷新预览")?;
        let dock = "id:profiler-dock";
        let original = app.screen().layout(dock)?.unwrap().bounds;
        assert_eq!(original.origin.x, px(40.));
        assert_eq!(original.size.width, px(1080.));
        let session = app.screen().layout("id:profiler-session")?.unwrap().bounds;
        let report = app.screen().layout("id:profiler-report")?.unwrap().bounds;
        assert_eq!(session.origin.y, report.origin.y);
        assert!(report.size.width > session.size.width);
        app.press("助手")?;
        app.wait_for("连续抓取或导入两份堆快照即可对比。")?;
        app.press("会话")?;
        app.wait_for("实时监控")?;
        app.press("最大化工具窗口")?;
        assert!(app.screen().layout(dock)?.unwrap().bounds.size.height > original.size.height);
        app.press("恢复工具窗口")?;
        assert_eq!(app.screen().layout(dock)?.unwrap().bounds, original);
        app.press("隐藏工具窗口")?;
        app.wait_for_gone(dock, Duration::from_secs(1))?;
        app.wait_for("刷新预览")
    }

    #[test]
    #[cfg(feature = "terminal")]
    fn terminal_dock_spans_the_workspace_and_restores_after_maximize() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<DockHarness>());
        // Rendering the Previewer between presses must not consume the
        // double-click interval on a busy runner.
        config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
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
        crate::store::seed_plugin_editor();
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(menu_bar_row())
            .child(view().flex_1())
            .child(when(store::status_bar_visible, status_bar))
    }

    #[component]
    fn PresentationHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        store::seed_plugin_editor();
        view()
            .w_full()
            .flex_col()
            .child(menu_bar_row())
            .child(text(|| {
                let size = store::pane_font_size(false);
                let wrap = store::pane_wrap(false);
                SharedString::from(format!("size={size}, wrap={wrap}"))
            }))
    }

    #[component]
    fn PresentationModeHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        store::seed_plugin_editor_arkts("const presentationProbe = 1;\nconst secondProbe = 2;\n");
        store::quick_preference(|p| {
            p.font_size = 18;
            p.interface.zoom_percent = 125;
        });
        store::toggle_bottom_panel();
        let probe =
            |key: &'static str, value: fn() -> String| text(move || format!("{key}={}", value()));
        view()
            .relative()
            .size_full()
            .flex_col()
            .child(crate::theme::display::attach())
            .child(workspace_shell())
            .child(
                view()
                    .absolute()
                    .left(px(2.))
                    .bottom(px(2.))
                    .flex_col()
                    .child(probe("mode", || {
                        store::presentation_mode_active().to_string()
                    }))
                    .child(probe("font", || store::pane_font_size(false).to_string()))
                    .child(probe("zoom", || crate::theme::display::zoom().to_string()))
                    .child(probe("pref-font", || {
                        store::preferences().font_size.to_string()
                    }))
                    .child(probe("pref-zoom", || {
                        store::preferences().interface.zoom_percent.to_string()
                    }))
                    .child(probe("content", || {
                        store::active_content().replace('\n', "|")
                    })),
            )
    }

    fn presentation_menu(app: &mut Headless, command: &str) -> Result<(), String> {
        app.press("Main Menu")?;
        app.press("View")?;
        app.press("Appearance")?;
        app.press(command)
    }

    #[test]
    fn presentation_mode_menu_hides_panels_and_restores_custom_typography() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PresentationModeHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1400.), px(900.));
        let mut app = Headless::start(config).expect("presentation mode menu");
        app.wait_for("mode=false")?;
        app.wait_for("font=18")?;
        app.wait_for("zoom=125")?;
        let left = app.screen().layout("id:workspace-left")?.unwrap().bounds;
        let dock = app.screen().layout("id:workspace-dock")?.unwrap().bounds;

        presentation_menu(&mut app, "Enter Presentation Mode")?;
        app.wait_for("mode=true")?;
        app.wait_for("font=31")?;
        app.wait_for("zoom=175")?;
        app.wait_for("pref-font=18")?;
        app.wait_for("pref-zoom=125")?;
        app.wait_for_gone("id:workspace-left", Duration::from_secs(1))?;
        app.wait_for_gone("id:workspace-dock", Duration::from_secs(1))?;
        app.wait_for_gone("id:workspace-footer", Duration::from_secs(1))?;

        // Escape leaves presentation mode, restores the exact panel geometry
        // and returns keyboard focus to the editor.
        app.press_key("escape")?;
        app.wait_for("mode=false")?;
        app.wait_for("font=18")?;
        app.wait_for("zoom=125")?;
        app.wait_for("pref-font=18")?;
        app.wait_for("pref-zoom=125")?;
        app.wait_for("id:workspace-left")?;
        app.wait_for("id:workspace-dock")?;
        app.wait_for("id:workspace-footer")?;
        assert_eq!(
            app.screen().layout("id:workspace-left")?.unwrap().bounds,
            left
        );
        assert_eq!(
            app.screen().layout("id:workspace-dock")?.unwrap().bounds,
            dock
        );
        app.press_key("y")?;
        app.wait_for("text:/content=.*y/")?;
        Ok(())
    }

    #[test]
    fn presentation_mode_keyboard_shortcut_and_escape_return_editor_focus() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PresentationModeHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1400.), px(900.));
        let mut app = Headless::start(config).expect("presentation mode keyboard");
        app.wait_for("mode=false")?;
        app.wait_for("font=18")?;
        app.press_key("ctrl+alt+shift+p")?;
        app.wait_for("mode=true")?;
        app.wait_for("font=31")?;
        app.wait_for("zoom=175")?;
        app.wait_for_gone("id:workspace-left", Duration::from_secs(1))?;
        app.wait_for_gone("id:workspace-footer", Duration::from_secs(1))?;
        app.press_key("x")?;
        app.wait_for("text:/content=.*x/")?;
        app.press_key("escape")?;
        app.wait_for("mode=false")?;
        app.wait_for("font=18")?;
        app.wait_for("zoom=125")?;
        app.wait_for("id:workspace-footer")?;
        app.press_key("y")?;
        app.wait_for("text:/content=.*y/")?;
        Ok(())
    }

    #[component]
    fn ZenModeHarness() -> impl IntoElement {
        crate::project_window("zen".into(), String::from("Zen"))
            .default_size(size(px(1160.), px(740.)))
            .content(|| {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                crate::plugins::initialize();
                crate::workbench::apply_keymap(Default::default());
                crate::workbench::bind(false);
                store::seed_plugin_editor_arkts("const zenProbe = 1;\n");
                store::quick_preference(|p| {
                    p.font_size = 18;
                    p.interface.zoom_percent = 125;
                });
                store::toggle_bottom_panel();
                let window = nsh_core::element::desktop::current_window();
                let probe = |key: &'static str, value: fn() -> String| {
                    text(move || format!("{key}={}", value()))
                };
                view()
                    .relative()
                    .size_full()
                    .flex_col()
                    .child(crate::theme::display::attach())
                    .child(
                        when(
                            || store::current_screen() == store::AppScreen::Workspace,
                            workspace_shell,
                        )
                        .otherwise(|| text("screen=Welcome")),
                    )
                    .child(crate::plugins::plugin_window())
                    .child(crate::controls::floating_context_menu_layer())
                    .child(
                        view()
                            .absolute()
                            .left(px(2.))
                            .bottom(px(2.))
                            .flex_col()
                            .child(probe("zen", || store::zen_mode_active().to_string()))
                            .child(probe("df", || store::distraction_free().to_string()))
                            .child(probe("pres", || {
                                store::presentation_mode_active().to_string()
                            }))
                            .child(probe("font", || store::pane_font_size(false).to_string()))
                            .child(probe("zoom", || crate::theme::display::zoom().to_string()))
                            .child(probe("content", || {
                                store::active_content().replace('\n', "|")
                            }))
                            .child(
                                crate::controls::secondary_button("Host Fullscreen", {
                                    let w = window.clone();
                                    move || w.set_mode(nsh_core::desktop::WindowMode::FullScreen)
                                })
                                .test_id("zen-host-fullscreen"),
                            )
                            .child(
                                crate::controls::secondary_button("Host Normal", {
                                    let w = window.clone();
                                    move || w.set_mode(nsh_core::desktop::WindowMode::Normal)
                                })
                                .test_id("zen-host-normal"),
                            )
                            .child(
                                crate::controls::secondary_button("Theme Dark", || {
                                    nsh_core::element::set_color_scheme(crate::Appearance::Dark);
                                })
                                .test_id("zen-theme-dark"),
                            )
                            .child(
                                crate::controls::secondary_button("Toggle DF", || {
                                    store::toggle_distraction_free();
                                })
                                .test_id("zen-toggle-df"),
                            )
                            .child(
                                crate::controls::popup(Placement::Bottom)
                                    .trigger(
                                        crate::controls::secondary_button("Zen Popover", || {})
                                            .test_id("zen-popover-trigger"),
                                    )
                                    .child(text("ZenPopoverBody")),
                            )
                            .child(
                                crate::controls::secondary_button(
                                    "Back Welcome",
                                    store::back_to_welcome,
                                )
                                .test_id("zen-back-welcome"),
                            ),
                    )
            })
    }

    fn wait_window_mode(
        app: &mut Headless,
        id: &str,
        expected: nsh_core::desktop::WindowMode,
    ) -> Result<(), String> {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while app
            .window_state(id)?
            .is_none_or(|state| state.mode != expected)
        {
            if std::time::Instant::now() >= deadline {
                return Err(format!(
                    "window {id} did not reach {expected:?}: {:?}",
                    app.window_state(id)?
                ));
            }
            let _ = app.next_change(Duration::from_millis(20));
        }
        Ok(())
    }

    #[test]
    fn zen_mode_toggles_from_windowed_and_fullscreen_starts_and_restores_layout_menu_and_focus()
    -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ZenModeHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1600.), px(960.));
        let mut app = Headless::start(config).expect("zen mode start");
        app.wait_for("zen=false")?;
        app.wait_for("id:workspace-left")?;
        app.wait_for("id:workspace-dock")?;
        app.wait_for("id:workspace-footer")?;
        app.wait_for("id:workspace-toolbar")?;
        wait_window_mode(&mut app, "zen", nsh_core::desktop::WindowMode::Normal)?;

        let left_bounds = app.screen().layout("id:workspace-left")?.unwrap().bounds;
        let dock_bounds = app.screen().layout("id:workspace-dock")?.unwrap().bounds;

        // Phase 1: Enter Zen Mode from Windowed state via View -> Appearance menu.
        presentation_menu(&mut app, "Enter Zen Mode")?;
        app.wait_for("zen=true")?;
        wait_window_mode(&mut app, "zen", nsh_core::desktop::WindowMode::FullScreen)?;
        app.wait_for("font=18")?;
        app.wait_for("zoom=125")?;
        app.wait_for_gone("id:workspace-left", Duration::from_secs(1))?;
        app.wait_for_gone("id:workspace-dock", Duration::from_secs(1))?;
        app.wait_for_gone("id:workspace-footer", Duration::from_secs(1))?;
        app.wait_for_gone("id:workspace-toolbar", Duration::from_secs(1))?;

        // Editor holds focus while in Zen Mode.
        app.press_key("z")?;
        app.wait_for("text:/content=.*z/")?;

        // Opening Find in File and pressing Escape closes transient Find first without leaving Zen Mode.
        app.press_key("ctrl+f")?;
        app.wait_for("id:find.query")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:find.query", Duration::from_secs(1))?;
        app.wait_for("zen=true")?;

        // Opening the top-level View menu while in Zen Mode and pressing Escape dismisses the menu
        // first without leaving Zen Mode.
        app.press("View")?;
        app.wait_for("Appearance")?;
        app.press_key("escape")?;
        app.wait_for_gone("Appearance", Duration::from_secs(1))?;
        app.wait_for("zen=true")?;

        // Opening a tracked Popover while in Zen Mode and pressing Escape closes the popover first.
        app.press("id:zen-popover-trigger")?;
        app.wait_for("ZenPopoverBody")?;
        app.press_key("escape")?;
        app.wait_for_gone("ZenPopoverBody", Duration::from_secs(1))?;
        app.wait_for("zen=true")?;

        // Next Escape exits Zen Mode and restores Normal window, tool windows, toolbar/menu, and focus.
        app.press_key("escape")?;
        app.wait_for("zen=false")?;
        wait_window_mode(&mut app, "zen", nsh_core::desktop::WindowMode::Normal)?;
        app.wait_for("id:workspace-left")?;
        app.wait_for("id:workspace-dock")?;
        app.wait_for("id:workspace-footer")?;
        app.wait_for("id:workspace-toolbar")?;
        assert_eq!(
            app.screen().layout("id:workspace-left")?.unwrap().bounds,
            left_bounds
        );
        assert_eq!(
            app.screen().layout("id:workspace-dock")?.unwrap().bounds,
            dock_bounds
        );
        app.press_key("a")?;
        app.wait_for("text:/content=.*a/")?;

        // Verify View -> Appearance shows "Enter Zen Mode" again after exit.
        presentation_menu(&mut app, "Enter Zen Mode")?;
        app.wait_for("zen=true")?;
        wait_window_mode(&mut app, "zen", nsh_core::desktop::WindowMode::FullScreen)?;
        app.press_key("ctrl+alt+shift+z")?;
        app.wait_for("zen=false")?;
        wait_window_mode(&mut app, "zen", nsh_core::desktop::WindowMode::Normal)?;

        // Phase 2: Enter Zen Mode from already FullScreen (+ Dark theme) and exit via shortcut / Find Action.
        app.press("id:zen-theme-dark")?;
        app.press("id:zen-host-fullscreen")?;
        wait_window_mode(&mut app, "zen", nsh_core::desktop::WindowMode::FullScreen)?;
        app.press_key("ctrl+alt+shift+z")?;
        app.wait_for("zen=true")?;
        app.wait_for_gone("id:workspace-left", Duration::from_secs(1))?;
        app.wait_for_gone("id:workspace-toolbar", Duration::from_secs(1))?;

        // Exit Zen Mode with keyboard shortcut: stays in FullScreen, restores panels, menu & editor focus.
        app.press_key("ctrl+alt+shift+z")?;
        app.wait_for("zen=false")?;
        wait_window_mode(&mut app, "zen", nsh_core::desktop::WindowMode::FullScreen)?;
        app.wait_for("id:workspace-left")?;
        app.wait_for("id:workspace-dock")?;
        app.wait_for("id:workspace-footer")?;
        app.wait_for("id:workspace-toolbar")?;
        app.press_key("b")?;
        app.wait_for("text:/content=.*b/")?;

        // Phase 3: FullScreen + Distraction Free -> Find Action -> Toggle Zen Mode -> Escape keeps DF=true & FullScreen.
        app.press("id:zen-toggle-df")?;
        app.wait_for("df=true")?;
        app.press_key("ctrl+shift+a")?;
        app.wait_for("id:workbench.query")?;
        app.type_text("id:workbench.query", "Toggle Zen Mode")?;
        app.wait_for("Toggle Zen Mode")?;
        app.press_key("enter")?;
        app.wait_for("zen=true")?;
        app.press_key("escape")?;
        app.wait_for("zen=false")?;
        app.wait_for("df=true")?;
        wait_window_mode(&mut app, "zen", nsh_core::desktop::WindowMode::FullScreen)?;
        Ok(())
    }

    #[test]
    fn zen_mode_exits_cleanly_on_external_fullscreen_exit_and_mode_switch() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ZenModeHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1600.), px(960.));
        let mut app = Headless::start(config).expect("zen mode external exit");
        app.wait_for("zen=false")?;
        app.wait_for("id:workspace-left")?;
        app.wait_for("id:workspace-dock")?;
        app.wait_for("id:workspace-toolbar")?;
        wait_window_mode(&mut app, "zen", nsh_core::desktop::WindowMode::Normal)?;

        // Enter Zen Mode from windowed start via View -> Appearance (`Normal` -> `FullScreen`).
        presentation_menu(&mut app, "Enter Zen Mode")?;
        app.wait_for("zen=true")?;
        wait_window_mode(&mut app, "zen", nsh_core::desktop::WindowMode::FullScreen)?;
        app.wait_for_gone("id:workspace-left", Duration::from_secs(1))?;
        app.wait_for_gone("id:workspace-toolbar", Duration::from_secs(1))?;

        // Simulating OS / external fullscreen exit automatically leaves Zen Mode and restores UI.
        app.press("id:zen-host-normal")?;
        wait_window_mode(&mut app, "zen", nsh_core::desktop::WindowMode::Normal)?;
        app.wait_for("zen=false")?;
        app.wait_for("id:workspace-left")?;
        app.wait_for("id:workspace-dock")?;
        app.wait_for("id:workspace-footer")?;
        app.wait_for("id:workspace-toolbar")?;
        app.press_key("m")?;
        app.wait_for("text:/content=.*m/")?;
        app.press("Main Menu")?;
        app.wait_for("View")?;
        app.press_key("escape")?;
        app.wait_for_gone("View", Duration::from_secs(1))?;

        // Switching Zen Mode -> Presentation Mode -> Escape cleanly resets window and restores panels.
        app.press_key("ctrl+alt+shift+z")?;
        app.wait_for("zen=true")?;
        wait_window_mode(&mut app, "zen", nsh_core::desktop::WindowMode::FullScreen)?;
        app.press_key("ctrl+alt+shift+p")?;
        app.wait_for("pres=true")?;
        app.wait_for("zen=false")?;
        wait_window_mode(&mut app, "zen", nsh_core::desktop::WindowMode::Normal)?;
        app.press_key("escape")?;
        app.wait_for("pres=false")?;
        app.wait_for("id:workspace-left")?;
        app.wait_for("id:workspace-dock")?;
        app.wait_for("id:workspace-toolbar")?;

        // Leaving a project back to Welcome while in Zen Mode cleanly exits Zen Mode & FullScreen.
        app.press_key("ctrl+alt+shift+z")?;
        app.wait_for("zen=true")?;
        wait_window_mode(&mut app, "zen", nsh_core::desktop::WindowMode::FullScreen)?;
        app.press("id:zen-back-welcome")?;
        app.wait_for("screen=Welcome")?;
        wait_window_mode(&mut app, "zen", nsh_core::desktop::WindowMode::Normal)?;
        app.wait_for("zen=false")?;
        Ok(())
    }

    #[component]
    fn TypographyHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        crate::plugins::initialize();
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        store::seed_plugin_editor_arkts(
            "const editorFontProbe = 1;\nconst secondProbe = 2;\nconst thirdProbe = 3;\nTODO boldProbe\n",
        );
        let mut rules = open_deveco_core::model::TodoRules::default();
        rules.rules[0].bold = true;
        let pattern = rules.rules[0].pattern.clone();
        let todo_path = std::path::PathBuf::from("active.ets");
        store::todo::index().update(move |index| {
            index.rules = Some(rules);
            index.items = std::rc::Rc::new(vec![open_deveco_core::TodoMatch {
                path: todo_path,
                line: 4,
                column: 1,
                name: pattern,
                text: "TODO boldProbe".into(),
            }]);
        });
        let action = |label: &'static str, id: &'static str, run: fn()| {
            crate::controls::secondary_button(label, run).test_id(id)
        };
        view()
            .size_full()
            .flex_col()
            .child(menu_bar_row())
            .child(crate::theme::display::attach())
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .child(action("UI 28", "probe-ui-28", || {
                        store::quick_preference(|p| p.interface.font_size = 28);
                    }))
                    .child(action("UI 14", "probe-ui-14", || {
                        store::quick_preference(|p| p.interface.font_size = 14);
                    }))
                    .child(action("Zoom 125", "probe-zoom-125", || {
                        store::quick_preference(|p| p.interface.zoom_percent = 125);
                    }))
                    .child(action("Zoom 100", "probe-zoom-100", || {
                        store::quick_preference(|p| p.interface.zoom_percent = 100);
                    }))
                    .child(action("Editor 16", "probe-editor-16", || {
                        store::quick_preference(|p| p.font_size = 16);
                    }))
                    .child(action("Editor 14", "probe-editor-14", || {
                        store::quick_preference(|p| p.font_size = 14);
                    }))
                    .child(action("Font JetBrains", "probe-font-jetbrains", || {
                        store::quick_preference(|p| p.editor_font = "JetBrains Mono".into());
                    }))
                    .child(action("Font Menlo", "probe-font-menlo", || {
                        store::quick_preference(|p| p.editor_font = "Menlo".into());
                    }))
                    .child(action("Font default", "probe-font-default", || {
                        store::quick_preference(|p| p.editor_font.clear());
                    }))
                    .child(action(
                        "Fallback PingFang",
                        "probe-fallback-pingfang",
                        || {
                            store::quick_preference(|p| p.fallback_font = "PingFang SC".into());
                        },
                    ))
                    .child(action("Fallback missing", "probe-fallback-missing", || {
                        store::quick_preference(|p| {
                            p.fallback_font = "Missing Fallback SC".into();
                        });
                    }))
                    .child(action("Fallback clear", "probe-fallback-clear", || {
                        store::quick_preference(|p| p.fallback_font.clear());
                    }))
                    .child(action("Main 300", "probe-main-300", || {
                        store::quick_preference(|p| p.font_weight = 300);
                    }))
                    .child(action("Main 400", "probe-main-400", || {
                        store::quick_preference(|p| p.font_weight = 400);
                    }))
                    .child(action("Main 500", "probe-main-500", || {
                        store::quick_preference(|p| p.font_weight = 500);
                    }))
                    .child(action("Bold 600", "probe-bold-600", || {
                        store::quick_preference(|p| p.bold_font_weight = 600);
                    }))
                    .child(action("Bold 700", "probe-bold-700", || {
                        store::quick_preference(|p| p.bold_font_weight = 700);
                    }))
                    .child(action("Split", "probe-split", || {
                        if let Some(index) = store::active_file_index() {
                            store::split_tab(index, store::SplitDirection::Right);
                        }
                    }))
                    .child(text("chromeProbe").text_size(px(12.))),
            )
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(crate::editor::editor_pane()),
            )
    }

    fn wait_span_font(app: &mut Headless, selector: &str, expected: f32) -> Result<(), String> {
        app.wait_until(
            &format!("`{selector}` at {expected}pt"),
            Duration::from_secs(2),
            |screen| {
                screen
                    .span_style(selector)
                    .is_ok_and(|style| (style.font_size.0 - expected).abs() < 0.1)
            },
        )
    }

    fn code_style(app: &Headless, editor: &str, probe: &str) -> Result<(f32, f32), String> {
        let style = app
            .screen()
            .span_style(&format!("id:{editor} >> text:/{probe}/"))?;
        Ok((style.font_size.0, style.line_height.0))
    }

    fn assert_code_style(
        app: &Headless,
        editor: &str,
        probe: &str,
        size: f32,
        line_height: f32,
    ) -> Result<(), String> {
        let (actual_size, actual_line_height) = code_style(app, editor, probe)?;
        if (actual_size - size).abs() > 0.1 || (actual_line_height - line_height).abs() > 0.1 {
            return Err(format!(
                "`{editor}` typography: expected {size}pt/{line_height}pt, got {actual_size}pt/{actual_line_height}pt"
            ));
        }
        Ok(())
    }

    fn wait_code_style(
        app: &mut Headless,
        editor: &str,
        probe: &str,
        size: f32,
        line_height: f32,
    ) -> Result<(), String> {
        let selector = format!("id:{editor} >> text:/{probe}/");
        app.wait_until(
            &format!("`{selector}` at {size}pt/{line_height}pt"),
            Duration::from_secs(2),
            |screen| {
                screen.span_style(&selector).is_ok_and(|style| {
                    (style.font_size.0 - size).abs() < 0.1
                        && (style.line_height.0 - line_height).abs() < 0.1
                })
            },
        )
    }

    fn view_menu(app: &mut Headless, command: &str) -> Result<(), String> {
        app.press("主菜单")?;
        app.press("视图")?;
        app.press("当前编辑器")?;
        app.press(command)
    }

    fn wait_editor_weights(app: &mut Headless, main: u16, bold: u16) -> Result<(), String> {
        app.wait_until(
            &format!("editor weights {main}/{bold}"),
            Duration::from_secs(2),
            |screen| {
                screen
                    .span_style("id:workspace-editor >> text:/editorFontProbe/")
                    .is_ok_and(|style| style.font_weight == main)
                    && screen
                        .span_style("id:workspace-editor >> text:/TODO/")
                        .is_ok_and(|style| style.font_weight == bold)
            },
        )
    }

    fn wait_editor_font_family(app: &mut Headless, expected: &str) -> Result<(), String> {
        app.wait_until(
            &format!("editor font family {expected}"),
            Duration::from_secs(2),
            |screen| {
                screen
                    .span_style("id:workspace-editor >> text:/editorFontProbe/")
                    .is_ok_and(|style| {
                        style
                            .font_family
                            .is_some_and(|family| family.name().as_ref() == expected)
                    })
            },
        )
    }

    #[test]
    fn editor_applies_primary_and_fallback_font_families_together() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<TypographyHarness>());
        config.environment.os = Os::Linux;
        config.viewport = Size::new(px(1100.), px(720.));
        let mut app = Headless::start(config).expect("editor fallback font");
        app.wait_for("id:workspace-editor")?;
        app.wait_for("text:/editorFontProbe/")?;

        app.press("id:probe-font-jetbrains")?;
        wait_editor_font_family(&mut app, "JetBrains Mono")?;
        app.press("id:probe-fallback-pingfang")?;
        wait_editor_font_family(&mut app, "JetBrains Mono, PingFang SC")?;

        // An unavailable fallback stays after the primary so the primary
        // glyphs keep their family and NSH skips the missing name.
        app.press("id:probe-fallback-missing")?;
        wait_editor_font_family(&mut app, "JetBrains Mono, Missing Fallback SC")?;

        // Clearing the fallback restores the primary-only stack.
        app.press("id:probe-fallback-clear")?;
        wait_editor_font_family(&mut app, "JetBrains Mono")?;

        // An unset primary keeps the default monospace first with the
        // fallback after it, matching the settings preview.
        app.press("id:probe-fallback-pingfang")?;
        app.press("id:probe-font-default")?;
        wait_editor_font_family(&mut app, "monospace, PingFang SC")?;

        app.press("id:probe-fallback-clear")?;
        app.press("id:probe-font-jetbrains")?;
        wait_editor_font_family(&mut app, "JetBrains Mono")?;
        app.press("id:probe-font-default")?;
        Ok(())
    }

    #[test]
    fn editor_applies_configured_main_and_bold_font_weights_and_fallbacks() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<TypographyHarness>());
        config.environment.os = Os::Linux;
        config.viewport = Size::new(px(1100.), px(720.));
        let mut app = Headless::start(config).expect("editor font weights");
        app.wait_for("id:workspace-editor")?;
        app.wait_for("text:/editorFontProbe/")?;
        wait_editor_weights(&mut app, 400, 700)?;

        app.press("id:probe-font-jetbrains")?;
        wait_editor_weights(&mut app, 400, 700)?;
        app.press("id:probe-main-300")?;
        wait_editor_weights(&mut app, 300, 700)?;
        app.press("id:probe-bold-600")?;
        wait_editor_weights(&mut app, 300, 600)?;
        app.press("id:probe-main-500")?;
        wait_editor_weights(&mut app, 500, 600)?;

        // Menlo supports only regular/bold: the same fallback as the settings
        // preview applies to the live editor.
        app.press("id:probe-font-menlo")?;
        wait_editor_weights(&mut app, 400, 700)?;

        app.press("id:probe-font-jetbrains")?;
        wait_editor_weights(&mut app, 500, 600)?;
        app.press("id:probe-main-400")?;
        app.press("id:probe-bold-700")?;
        wait_editor_weights(&mut app, 400, 700)?;
        app.press("id:probe-font-default")?;
        wait_editor_weights(&mut app, 400, 700)?;
        Ok(())
    }

    #[test]
    fn interface_font_size_keeps_source_typography_while_zoom_and_split_work() -> Result<(), String>
    {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<TypographyHarness>());
        config.environment.os = Os::Linux;
        config.viewport = Size::new(px(1100.), px(720.));
        let mut app = Headless::start(config).expect("editor typography");
        app.wait_for("id:workspace-editor")?;
        app.wait_for("text:/editorFontProbe/")?;
        wait_code_style(&mut app, "workspace-editor", "editorFontProbe", 14., 21.)?;
        wait_span_font(&mut app, "text:/chromeProbe/", 12.)?;

        // Interface text grows; the source editor keeps its own size and row
        // height, including its decorations and split pane.
        app.press("id:probe-ui-28")?;
        wait_span_font(&mut app, "text:/chromeProbe/", 24.)?;
        assert_code_style(&app, "workspace-editor", "editorFontProbe", 14., 21.)?;

        // Editor font preferences remain independent of the interface size.
        app.press("id:probe-editor-16")?;
        wait_code_style(&mut app, "workspace-editor", "editorFontProbe", 16., 24.)?;
        app.press("id:probe-editor-14")?;
        wait_code_style(&mut app, "workspace-editor", "editorFontProbe", 14., 21.)?;

        // Per-file zoom commands still change the visible code size and reset
        // restores the editor preference rather than the interface scale.
        view_menu(&mut app, "增大字号")?;
        wait_code_style(&mut app, "workspace-editor", "editorFontProbe", 15., 22.5)?;
        view_menu(&mut app, "重置字号")?;
        wait_code_style(&mut app, "workspace-editor", "editorFontProbe", 14., 21.)?;

        // Splitting keeps both panes on editor typography; zooming and reset
        // target the focused pane only.
        app.press("id:probe-split")?;
        app.wait_for("id:split-editor")?;
        app.press("id:split-editor-tab-0")?;
        wait_code_style(&mut app, "split-editor", "editorFontProbe", 14., 21.)?;
        view_menu(&mut app, "增大字号")?;
        wait_code_style(&mut app, "split-editor", "editorFontProbe", 15., 22.5)?;
        view_menu(&mut app, "重置字号")?;
        wait_code_style(&mut app, "split-editor", "editorFontProbe", 14., 21.)?;
        assert_code_style(&app, "workspace-editor", "editorFontProbe", 14., 21.)?;

        // IDE zoom still enlarges every region: in the embedded host zoom
        // stays in the global text scale after interface-size compensation.
        app.press("id:probe-zoom-125")?;
        wait_span_font(&mut app, "text:/chromeProbe/", 30.)?;
        wait_code_style(&mut app, "workspace-editor", "editorFontProbe", 17.5, 26.25)?;
        wait_code_style(&mut app, "split-editor", "editorFontProbe", 17.5, 26.25)?;
        app.press("id:probe-zoom-100")?;
        wait_span_font(&mut app, "text:/chromeProbe/", 24.)?;
        wait_code_style(&mut app, "workspace-editor", "editorFontProbe", 14., 21.)?;

        // Returning the interface size to the default restores chrome text
        // and leaves the editor typography untouched.
        app.press("id:probe-ui-14")?;
        wait_span_font(&mut app, "text:/chromeProbe/", 12.)?;
        assert_code_style(&app, "workspace-editor", "editorFontProbe", 14., 21.)?;
        assert_code_style(&app, "split-editor", "editorFontProbe", 14., 21.)?;
        Ok(())
    }

    #[test]
    fn view_menu_resets_font_size_without_losing_soft_wrap() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PresentationHarness>());
        config.environment.os = Os::Linux;
        config.viewport = Size::new(px(1060.), px(720.));
        let mut app = Headless::start(config).expect("editor presentation menu");
        app.wait_for("size=14, wrap=false")?;
        for (command, expected) in [
            ("当前编辑器自动换行", "size=14, wrap=true"),
            ("增大字号", "size=15, wrap=true"),
            ("重置字号", "size=14, wrap=true"),
            ("减小字号", "size=13, wrap=true"),
            ("当前编辑器自动换行", "size=13, wrap=false"),
        ] {
            app.press("主菜单")?;
            app.press("视图")?;
            app.press("当前编辑器")?;
            app.press(command)?;
            app.wait_for(expected)?;
        }
        Ok(())
    }

    #[component]
    fn ExecutionHarness() -> impl IntoElement {
        use crate::controls::secondary_button;
        use open_deveco_core::{BuildTask, DebugSessionStatus};
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        store::seed_plugin_editor();
        let show = |label: &'static str, job, session: Option<DebugSessionStatus>| {
            secondary_button(label, move || store::simulate(job, session.clone()))
        };
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(menu_bar_row())
            .child(
                view()
                    .flex_row()
                    .child(show("Sync", Some(Activity::Sync), None))
                    .child(show("Build", Some(Activity::Build(BuildTask::Build)), None))
                    .child(show("Deploy", Some(Activity::Run), None))
                    .child(show("Attach", Some(Activity::Debug), None))
                    .child(show("Running", None, Some(DebugSessionStatus::Running)))
                    .child(show(
                        "Break",
                        None,
                        Some(DebugSessionStatus::Paused {
                            thread_id: 1,
                            reason: "breakpoint".into(),
                        }),
                    ))
                    .child(show("End", None, Some(DebugSessionStatus::Stopped))),
            )
            .child(crate::panels::logs_panel())
            .child(when(store::status_bar_visible, status_bar))
    }

    #[test]
    fn toolbar_follows_the_active_job_and_live_debug_session() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ExecutionHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(840.), px(560.));
        let mut app = Headless::start(config).expect("start execution toolbar");
        let timeout = Duration::from_secs(1);
        app.wait_for("id:toolbar.build")?;
        for (action, id) in [
            ("Sync", "sync"),
            ("Build", "build"),
            ("Deploy", "run"),
            ("Attach", "debug"),
        ] {
            app.press(action)?;
            app.wait_for(&format!("id:toolbar.{id}.progress"))?;
            app.wait_for_gone(&format!("id:toolbar.{id}"), timeout)?;
            app.wait_for("id:build-panel-progress")?;
            app.wait_for("id:panels.build_cancel")?;
            assert!(
                !app.screen()
                    .layout("id:toolbar.config-more")?
                    .unwrap()
                    .clipped
            );
            if action == "Build" {
                app.press("id:panels.build_cancel")?;
                app.wait_for("正在停止任务…")?;
            }
        }
        app.press("Running")?;
        app.wait_for("id:panels.debug_pause")?;
        app.wait_for("id:panels.debug_stop")?;
        app.wait_for("调试运行中")?;
        app.wait_for_gone("id:build-panel-progress", timeout)?;
        app.wait_for_gone("id:panels.build_cancel", timeout)?;
        app.press("Break")?;
        app.wait_for("id:panels.debug_continue")?;
        app.wait_for("调试已暂停")?;
        app.wait_for_gone("id:panels.debug_pause", timeout)?;
        app.press("End")?;
        app.wait_for("id:toolbar.debug")?;
        app.wait_for_gone("id:panels.debug_stop", timeout)?;
        Ok(())
    }

    #[test]
    fn toolbar_adapts_to_resizing_and_keeps_each_action_accessible() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ToolbarHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.0), px(560.0));
        let mut app = Headless::start(config).expect("start toolbar");
        app.wait_for("id:toolbar.project")?;
        for width in [1160.0, 840.0, 1500.0, 840.0] {
            app.set_viewport(Size::new(px(width), px(560.0)))?;
            app.wait_for_gone("主菜单", Duration::from_secs(1))?;
            let header = app.screen().layout("id:workspace-toolbar")?.unwrap().bounds;
            assert!(header.size.height <= px(40.));
            assert!(app.screen().layout("id:workspace-path")?.is_none());
            app.wait_for("id:tasks.trigger")?;
            let mut right = px(0.0);
            for label in [
                "toolbar.project",
                "toolbar.vcs",
                "toolbar.build",
                "toolbar.run_config",
                "toolbar.device",
                "toolbar.run",
                "toolbar.debug",
                "attach.menu",
                "toolbar.config-more",
            ] {
                let label = &format!("id:{label}");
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
        }
        Ok(())
    }

    #[test]
    fn status_messages_and_widgets_do_not_overlap_on_resize() -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            ToolbarHarness,
        >()))
        .unwrap();
        app.wait_for("id:status.widgets")?;
        for width in [1160., 840., 490., 1400.] {
            app.set_viewport(Size::new(px(width), px(560.)))?;
            let messages = app.screen().layout("id:status.messages")?.unwrap().bounds;
            let widgets = app.screen().layout("id:status.widgets")?.unwrap().bounds;
            assert!(
                messages.right() <= widgets.left(),
                "status collision at {width}"
            );
        }
        Ok(())
    }

    #[test]
    fn status_locale_shows_hover_and_switches_language() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ToolbarHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.0), px(560.0));
        let mut app = Headless::start(config).expect("start toolbar locale test");

        app.wait_for("id:status-locale")?;
        let bg = |app: &Headless| {
            app.screen()
                .view_style("id:status-locale")
                .unwrap()
                .unwrap()
                .background_color
        };
        let idle = bg(&app);
        app.hover("id:status-locale")?;
        assert_ne!(idle, bg(&app));

        app.press("id:status-locale")?;
        app.press("English")?;
        app.wait_for("EN")?;
        app.press("id:status-locale")?;
        app.press("简体中文")?;
        app.wait_for("简")?;
        Ok(())
    }

    #[component]
    fn ProjectToolbar() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::store::seed_plugin_editor();
        view()
            .size_full()
            .flex_col()
            .child(menu_bar_row())
            .child(crate::windows::wireless::dialog())
            .child(crate::windows::troubleshoot::dialog())
            .child(crate::windows::configurations::window())
            .child(crate::windows::configurations::delete_dialog())
            .child(crate::windows::test_configuration::window())
    }

    #[test]
    fn configuration_menu_edits_profiles_in_the_originating_project() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ProjectToolbar>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1280.), px(800.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:toolbar.run_config")?;
        app.press("id:toolbar.run_config")?;
        app.wait_for("id:toolbar.more-config.0")?;
        app.press("id:toolbar.more-config.0")?;
        app.wait_for("id:toolbar.edit-config.0")?;
        app.press("id:toolbar.edit-config.0")?;
        app.wait_for("id:configuration-name")?;
        app.press("Cancel")?;
        app.wait_for_gone("id:configuration-name", std::time::Duration::from_secs(1))?;

        app.wait_for("id:toolbar.run_config")?;
        app.press("id:toolbar.run_config")?;
        app.wait_for("text:Edit Configurations…")?;
        app.press("text:Edit Configurations…")?;
        app.wait_for("id:configuration-name")?;
        app.press("Cancel")?;
        app.wait_for_gone("id:configuration-name", std::time::Duration::from_secs(1))?;
        Ok(())
    }

    #[test]
    fn device_menu_opens_connection_dialogs_in_its_own_project() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ProjectToolbar>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1280.), px(720.));
        let mut app = Headless::start(config).unwrap();
        for (entry, close) in [
            ("IP Connection", "id:wireless.close"),
            ("Troubleshoot Device Connections", "id:hdc-ok"),
            ("IP Connection", "id:wireless.close"),
        ] {
            app.wait_for("id:toolbar.device")?;
            app.press("id:toolbar.device")?;
            app.wait_for(entry)?;
            app.press(entry)?;
            app.wait_for(close)?;
            app.press(close)?;
            app.wait_for_gone(close, std::time::Duration::from_secs(1))?;
        }
        Ok(())
    }

    #[test]
    fn top_toolbar_exposes_vcs_build_run_config_and_device_menus() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ToolbarHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1280.0), px(720.0));
        let mut app = Headless::start(config).expect("start top toolbar menu test");

        app.wait_for("id:toolbar.vcs")?;
        app.press("id:toolbar.vcs")?;
        app.wait_for("创建 Git 仓库")?;
        // The trigger and the command now share the same title.
        assert!(
            app.screen()
                .texts()
                .iter()
                .filter(|&&t| t == "版本控制")
                .count()
                >= 2
        );
        app.press_key("escape")?;

        app.wait_for("id:toolbar.build")?;
        app.press("id:toolbar.build")?;
        app.wait_for("构建操作")?;
        app.wait_for("清理工程")?;
        app.wait_for("构建分析器")?;
        app.press_key("escape")?;

        app.wait_for("id:toolbar.run_config")?;
        app.press("id:toolbar.run_config")?;
        app.wait_for("运行与调试操作")?;
        app.wait_for("编辑配置…")?;
        app.press_key("escape")?;

        app.wait_for("id:toolbar.device")?;
        app.press("id:toolbar.device")?;
        app.wait_for("Huawei Previewer")?;
        app.wait_for("id:toolbar.device.previewer")?;
        app.wait_for("选择多个设备…")?;
        app.wait_for("IP 连接")?;
        app.wait_for("排查设备连接问题")?;
        app.wait_for("设备管理器...")?;
        Ok(())
    }

    #[component]
    fn PreviewerMenuHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::store::seed_plugin_editor();
        view()
            .size_full()
            .flex_col()
            .child(menu_bar_row())
            .child(text(|| {
                format!(
                    "preview_rev={} selected_device={}",
                    store::preview_revision(),
                    store::selected_device_id().unwrap_or_else(|| "none".into())
                )
            }))
    }

    #[test]
    fn device_menu_previewer_opens_preview_without_changing_target_device() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PreviewerMenuHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1280.), px(720.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("preview_rev=0 selected_device=none")?;
        app.wait_for("id:toolbar.device")?;
        app.press("id:toolbar.device")?;
        app.wait_for("Huawei Previewer")?;
        app.wait_for("id:toolbar.device.previewer")?;

        // Escape cancels and closes the dropdown without modifying selection.
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:toolbar.device.previewer",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("preview_rev=0 selected_device=none")?;

        // Re-opening and selecting Previewer triggers the Previewer panel.
        app.press("id:toolbar.device")?;
        app.wait_for("id:toolbar.device.previewer")?;
        app.press("id:toolbar.device.previewer")?;
        app.wait_for_gone(
            "id:toolbar.device.previewer",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("preview_rev=1 selected_device=none")?;
        Ok(())
    }

    #[test]
    fn left_stripe_uses_concise_defaults_and_custom_pinning() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<DockHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1280.0), px(820.0));
        let mut app = Headless::start(config).expect("start stripe test");
        let timeout = Duration::from_secs(1);

        app.wait_for("id:stripe.more")?;
        app.wait_for("性能分析器")?;
        app.wait_for("终端")?;
        app.wait_for_gone("云开发", timeout)?;
        app.wait_for_gone("测试", timeout)?;

        app.press("id:stripe.more")?;
        app.wait_for("id:stripe.open.testing.title")?;
        app.wait_for("id:stripe.pin.testing.title")?;
        app.press("id:stripe.pin.testing.title")?;
        app.wait_for("测试")?;

        app.press("id:stripe.reset")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:stripe.reset", timeout)?;
        app.wait_for_gone("测试", timeout)?;

        app.press("id:stripe.more")?;
        app.wait_for("测试")?;
        app.press("测试")?;
        app.wait_for_gone("id:stripe.reset", timeout)?;
        app.wait_for("测试")?;
        Ok(())
    }

    #[component]
    fn EditorContextHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        crate::store::seed_plugin_editor();
        workspace_shell()
    }

    #[component]
    fn TreeContextHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        crate::store::seed_sample_workspace_tree();
        view()
            .size_full()
            .child(workspace_shell())
            .child(crate::panels::search::window())
    }

    #[test]
    fn editor_right_click_opens_in_window_context_menu() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<EditorContextHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1280.0), px(740.0));
        let mut app = Headless::start(config).expect("start editor context menu test");

        app.wait_for("id:workspace-editor")?;
        app.right_click("id:workspace-editor")?;
        app.wait_for("剪切")?;
        app.wait_for("复制")?;
        app.wait_for("复制路径/引用…")?;
        app.press("查找")?;
        app.wait_for("id:find.query")?;
        Ok(())
    }

    #[test]
    fn left_stripe_right_click_unpins_tool() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<DockHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1280.0), px(820.0));
        let mut app = Headless::start(config).expect("start stripe context menu test");
        let timeout = Duration::from_secs(1);

        app.wait_for("结构")?;
        app.right_click("结构")?;
        app.wait_for("从工具栏取消固定")?;
        app.press("从工具栏取消固定")?;
        app.wait_for_gone("结构", timeout)?;

        app.press("id:stripe.more")?;
        app.wait_for("id:stripe.pin.tabs.structure")?;
        app.press("id:stripe.pin.tabs.structure")?;
        app.press_key("escape")?;
        app.wait_for("结构")?;
        Ok(())
    }

    #[test]
    fn tree_find_in_files_keeps_the_directory_after_switching_tools() -> Result<(), String> {
        for node in ["entry/src", "entry/src/Index.ets"] {
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<TreeContextHarness>());
            config.environment.os = Os::MacOs;
            config.viewport = Size::new(px(1280.), px(740.));
            let mut app = Headless::start(config).expect("project context");
            let row = format!("id:project-node:{node}");
            app.wait_for(&row)?;
            app.right_click(&row)?;
            app.press("在项目中查找…")?;
            app.wait_for("id:search.query")?;
            let directory = std::path::Path::new("/samples/Atlas").join("entry/src");
            app.wait_for(&directory.to_string_lossy())?;
            app.press("id:search.clear_directory")?;
            app.wait_for_gone("id:search.directory", Duration::from_secs(1))?;
        }
        Ok(())
    }

    #[test]
    fn project_tree_right_click_exposes_file_and_empty_area_menus() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<TreeContextHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1280.0), px(740.0));
        let mut app = Headless::start(config).expect("start project tree context menu test");
        let timeout = Duration::from_secs(1);

        app.wait_for("id:project-node:entry/src/Index.ets")?;
        app.right_click("id:project-node:entry/src/Index.ets")?;
        app.wait_for("打开")?;
        app.wait_for("向右拆分")?;
        app.wait_for("复制路径/引用…")?;
        app.wait_for("打开于")?;
        app.press_key("escape")?;
        app.wait_for_gone("复制路径/引用…", timeout)?;

        app.wait_for("id:project-tree-scroll")?;
        app.right_click("id:project-tree-scroll")?;
        app.wait_for("新建文件…")?;
        app.wait_for("全部展开")?;
        app.wait_for("全部折叠")?;
        Ok(())
    }

    #[test]
    fn simulator_targets_distinguish_missing_unsupported_and_ready_states() {
        let supported = vec!["liteWearable".to_owned(), "smart_vision".to_owned()];
        let phone_only = vec!["phone".to_owned()];
        assert_eq!(
            simulator_target_status(SimulatorTarget::LiteWearable, &supported, false),
            SimulatorStatus::ToolMissing
        );
        assert_eq!(
            simulator_target_status(SimulatorTarget::SmartVision, &supported, false),
            SimulatorStatus::ToolMissing
        );
        assert_eq!(
            simulator_target_status(SimulatorTarget::LiteWearable, &phone_only, true),
            SimulatorStatus::Unsupported
        );
        assert_eq!(
            simulator_target_status(SimulatorTarget::SmartVision, &phone_only, true),
            SimulatorStatus::Unsupported
        );
        assert_eq!(
            simulator_target_status(SimulatorTarget::LiteWearable, &supported, true),
            SimulatorStatus::Ready
        );
        assert_eq!(
            simulator_target_status(SimulatorTarget::SmartVision, &supported, true),
            SimulatorStatus::Ready
        );
    }

    #[test]
    fn simulator_tool_detection_requires_matching_external_binary() {
        let empty = open_deveco_core::ToolchainSettings::default();
        assert!(!simulator_tool_available(
            SimulatorTarget::LiteWearable,
            &empty
        ));
        assert!(!simulator_tool_available(
            SimulatorTarget::SmartVision,
            &empty
        ));

        let dir = tempfile::tempdir().expect("temp sdk dir");
        let lite_bin = dir.path().join("previewer/liteWearable");
        std::fs::create_dir_all(lite_bin.parent().unwrap()).unwrap();
        std::fs::write(&lite_bin, b"stub").unwrap();
        let tc = open_deveco_core::ToolchainSettings {
            sdk_path: Some(dir.path().display().to_string()),
            ..Default::default()
        };
        assert!(simulator_tool_available(SimulatorTarget::LiteWearable, &tc));
        assert!(!simulator_tool_available(SimulatorTarget::SmartVision, &tc));
    }

    struct RestoreConfigServices(open_deveco_core::AppServices);
    impl Drop for RestoreConfigServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    struct MockCrossConfigProject {
        saves: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        saved: std::sync::Mutex<Option<open_deveco_core::RunConfigurations>>,
    }
    impl MockCrossConfigProject {
        fn new(saves: std::sync::Arc<std::sync::atomic::AtomicUsize>) -> Self {
            Self {
                saves,
                saved: std::sync::Mutex::new(None),
            }
        }
    }
    impl open_deveco_core::ProjectService for MockCrossConfigProject {
        fn name(&self) -> &'static str {
            "mock-config-project"
        }
        fn detect_project(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            Ok(arkui_x_test_project(root))
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(
            &self,
            _: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn list_project_files(
            &self,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<String> {
            Ok(String::new())
        }
        fn write_project_file(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn rename_project_file(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
            _: bool,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn index_resources(
            &self,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(open_deveco_core::ToolchainSettings::default())
        }
        fn save_toolchain_settings(
            &self,
            _: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(
            &self,
            _: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(open_deveco_core::ToolchainSettings::default())
        }
        fn watch_workspace(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn load_run_configurations(
            &self,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Option<open_deveco_core::RunConfigurations>> {
            Ok(self.saved.lock().unwrap().clone())
        }
        fn save_run_configurations(
            &self,
            _: &std::path::Path,
            profiles: &open_deveco_core::RunConfigurations,
        ) -> open_deveco_core::CoreResult<()> {
            self.saves
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            *self.saved.lock().unwrap() = Some(profiles.clone());
            Ok(())
        }
    }

    fn arkui_x_test_project(root: &std::path::Path) -> open_deveco_core::ProjectInfo {
        open_deveco_core::ProjectInfo {
            arkui_x: Some(open_deveco_core::ArkUiXInfo {
                bridge: Some(root.join(".arkui-x")),
                config: None,
                android: Some(root.join(".arkui-x/android")),
                ios: Some(root.join(".arkui-x/ios")),
            }),
            name: "cross-demo".into(),
            root: root.to_path_buf(),
            bundle_name: Some("com.example.cross".into()),
            modules: vec![open_deveco_core::ModuleInfo {
                name: "entry".into(),
                kind: open_deveco_core::ModuleKind::Entry,
                root: root.join("entry"),
                targets: vec![open_deveco_core::ModuleTargetInfo {
                    name: "default".into(),
                    apply_to_products: Vec::new(),
                }],
                abilities: vec!["EntryAbility".into()],
                device_types: Vec::new(),
            }],
            products: vec![open_deveco_core::ProductInfo {
                name: "default".into(),
                ..Default::default()
            }],
            build_modes: Vec::new(),
        }
    }

    #[test]
    fn inline_debug_disabled_on_arkui_x_row_without_switching_active_configuration_or_failing_session()
    -> Result<(), String> {
        use open_deveco_core::arkui_x::ArkUiXTarget;
        use open_deveco_core::{RunConfiguration, RunConfigurations};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        #[component]
        fn InlineDebugHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            crate::store::seed_plugin_editor();
            let root = std::env::temp_dir().join("open-deveco-test-inline-debug");
            profiles::seed_profiles_for_test(
                arkui_x_test_project(&root),
                RunConfigurations {
                    items: vec![
                        RunConfiguration {
                            name: "HarmonyApp".into(),
                            module_name: "entry".into(),
                            target: BuildTarget::Hap,
                            ..Default::default()
                        },
                        RunConfiguration {
                            name: "CrossAndroid".into(),
                            module_name: "entry".into(),
                            target: BuildTarget::ArkUiX(ArkUiXTarget::AndroidApk),
                            ..Default::default()
                        },
                    ],
                    active: 0,
                },
            );
            view()
                .size_full()
                .flex_col()
                .child(test_run_controls())
                .child(crate::windows::configurations::window())
                .child(text(|| {
                    format!(
                        "active={} run_tabs={} debug_tabs={}",
                        store::selected_module_label(),
                        store::run_output::tabs().len(),
                        store::debug_sessions::tabs().len()
                    )
                }))
        }

        let saves = Arc::new(AtomicUsize::new(0));
        let _restore = RestoreConfigServices(crate::services::default_services());
        let mut services = crate::services::test_services();
        services.project = Arc::new(MockCrossConfigProject::new(Arc::clone(&saves)));
        crate::services::set_app_services(services);

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<InlineDebugHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1280.), px(720.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("id:toolbar.run_config")?;
        app.wait_for("active=HarmonyApp run_tabs=0 debug_tabs=0")?;
        assert!(app.screen().enabled("id:toolbar.debug")?);

        app.press("id:toolbar.run_config")?;
        app.wait_for("id:toolbar.debug-config.0")?;
        app.wait_for("id:toolbar.debug-config.1")?;

        assert!(app.screen().enabled("id:toolbar.debug-config.0")?);
        assert!(
            app.screen()
                .press_target("id:toolbar.debug-config.0")?
                .is_some()
        );
        assert_eq!(
            app.screen()
                .view_style("id:toolbar.debug-config.0")?
                .unwrap()
                .opacity,
            1.0
        );
        assert_eq!(
            app.screen()
                .accessibility(Some("id:toolbar.debug-config.0"))?
                .unwrap()
                .label
                .as_deref(),
            Some("Debug")
        );

        assert!(!app.screen().enabled("id:toolbar.debug-config.1")?);
        assert!(
            app.screen()
                .press_target("id:toolbar.debug-config.1")?
                .is_none()
        );
        assert!(app.screen().enabled("id:toolbar.run-config.1")?);
        assert_eq!(
            app.screen()
                .view_style("id:toolbar.debug-config.1")?
                .unwrap()
                .opacity,
            0.35
        );
        assert_eq!(
            app.screen()
                .accessibility(Some("id:toolbar.debug-config.1"))?
                .unwrap()
                .label
                .as_deref(),
            Some("Debug — Use Run to launch an ArkUI-X app without the HarmonyOS debugger.")
        );

        app.hover("id:toolbar.debug-config.1")?;
        app.wait_for("Debug — Use Run to launch an ArkUI-X app without the HarmonyOS debugger.")?;
        app.wait_for("active=HarmonyApp run_tabs=0 debug_tabs=0")?;

        // Tab from window start past the trigger, Row 0 (select + run + debug + more),
        // and Row 1 (select + run); disabled Row 1 debug is skipped so Tab 8 lands
        // directly on Row 1's More button, where Return opens its Edit/Delete submenu.
        for _ in 0..8 {
            app.press_key("tab")?;
        }
        app.press_key("return")?;
        app.wait_for("id:toolbar.edit-config.1")?;
        app.press_key("return")?;
        app.wait_for("id:configuration-name")?;
        assert_eq!(
            app.screen().input_text("id:configuration-name")?,
            Some("CrossAndroid")
        );
        assert_eq!(saves.load(Ordering::Relaxed), 0);
        app.wait_for("active=HarmonyApp run_tabs=0 debug_tabs=0")?;
        app.press("Cancel")?;
        app.wait_for_gone("id:configuration-name", std::time::Duration::from_secs(1))?;

        app.press("id:toolbar.run_config")?;
        app.wait_for("CrossAndroid")?;
        app.press("CrossAndroid")?;
        app.wait_for("active=CrossAndroid run_tabs=0 debug_tabs=0")?;
        assert!(!app.screen().enabled("id:toolbar.debug")?);
        assert_eq!(
            app.screen()
                .view_style("id:toolbar.debug")?
                .unwrap()
                .opacity,
            0.4
        );
        app.hover("id:toolbar.debug")?;
        app.wait_for("text:/Use Run to launch an ArkUI-X app without the HarmonyOS debugger/")?;

        app.press("id:toolbar.run_config")?;
        app.wait_for("HarmonyApp")?;
        app.press("HarmonyApp")?;
        app.wait_for("active=HarmonyApp run_tabs=0 debug_tabs=0")?;
        assert!(app.screen().enabled("id:toolbar.debug")?);
        Ok(())
    }

    #[test]
    fn inline_run_disabled_on_build_only_arkui_x_row_and_updates_reactively() -> Result<(), String>
    {
        use open_deveco_core::ThemeMode;
        use open_deveco_core::arkui_x::ArkUiXTarget;
        use open_deveco_core::{RunConfiguration, RunConfigurations};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        #[component]
        fn InlineRunHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            crate::store::seed_plugin_editor();
            let root = std::env::temp_dir().join("open-deveco-test-inline-run");
            profiles::seed_profiles_for_test(
                arkui_x_test_project(&root),
                RunConfigurations {
                    items: vec![
                        RunConfiguration {
                            name: "CrossApk".into(),
                            module_name: "entry".into(),
                            target: BuildTarget::ArkUiX(ArkUiXTarget::AndroidApk),
                            ..Default::default()
                        },
                        RunConfiguration {
                            name: "CrossAab".into(),
                            module_name: "entry".into(),
                            target: BuildTarget::ArkUiX(ArkUiXTarget::AndroidAab),
                            ..Default::default()
                        },
                        RunConfiguration {
                            name: "CrossFramework".into(),
                            module_name: "entry".into(),
                            target: BuildTarget::ArkUiX(ArkUiXTarget::IosFramework),
                            ..Default::default()
                        },
                    ],
                    active: 0,
                },
            );
            view()
                .size_full()
                .flex_col()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(toolbar::build_menu())
                        .child(test_run_controls()),
                )
                .child(crate::controls::secondary_button("Dark Theme", || {
                    crate::theme::preview(
                        open_deveco_core::ThemeSettings {
                            mode: ThemeMode::Dark,
                            ..Default::default()
                        },
                        None,
                    );
                }))
                .child(crate::controls::secondary_button("Light Theme", || {
                    crate::theme::preview(
                        open_deveco_core::ThemeSettings {
                            mode: ThemeMode::Light,
                            ..Default::default()
                        },
                        None,
                    );
                }))
                .child(crate::windows::configurations::window())
                .child(text(|| {
                    format!(
                        "active={} run_tabs={} debug_tabs={}",
                        store::selected_module_label(),
                        store::run_output::tabs().len(),
                        store::debug_sessions::tabs().len()
                    )
                }))
        }

        let saves = Arc::new(AtomicUsize::new(0));
        let _restore = RestoreConfigServices(crate::services::default_services());
        let mut services = crate::services::test_services();
        services.project = Arc::new(MockCrossConfigProject::new(Arc::clone(&saves)));
        crate::services::set_app_services(services);

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<InlineRunHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1280.), px(720.));
        let mut app = Headless::start(config).unwrap();

        app.wait_for("id:toolbar.run_config")?;
        app.wait_for("active=CrossApk run_tabs=0 debug_tabs=0")?;
        assert!(app.screen().enabled("id:toolbar.run")?);
        assert!(app.screen().enabled("label:Build")?);

        for theme_btn in ["Light Theme", "Dark Theme"] {
            app.press(theme_btn)?;
            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.run-config.0")?;
            app.wait_for("id:toolbar.run-config.1")?;
            app.wait_for("id:toolbar.run-config.2")?;

            assert!(app.screen().enabled("id:toolbar.run-config.0")?);
            assert!(
                app.screen()
                    .press_target("id:toolbar.run-config.0")?
                    .is_some()
            );
            assert_eq!(
                app.screen()
                    .view_style("id:toolbar.run-config.0")?
                    .unwrap()
                    .opacity,
                1.0
            );
            assert_eq!(
                app.screen()
                    .accessibility(Some("id:toolbar.run-config.0"))?
                    .unwrap()
                    .label
                    .as_deref(),
                Some("Run")
            );

            assert!(!app.screen().enabled("id:toolbar.run-config.1")?);
            assert!(
                app.screen()
                    .press_target("id:toolbar.run-config.1")?
                    .is_none()
            );
            assert!(app.screen().enabled("id:toolbar.more-config.1")?);
            assert_eq!(
                app.screen()
                    .view_style("id:toolbar.run-config.1")?
                    .unwrap()
                    .opacity,
                0.35
            );
            assert_eq!(
                app.screen()
                    .accessibility(Some("id:toolbar.run-config.1"))?
                    .unwrap()
                    .label
                    .as_deref(),
                Some("Run — Build only. Choose an Android APK or iOS app to run.")
            );

            assert!(!app.screen().enabled("id:toolbar.run-config.2")?);
            assert!(app.screen().enabled("id:toolbar.more-config.2")?);
            app.hover("id:toolbar.run-config.1")?;
            app.wait_for("Run — Build only. Choose an Android APK or iOS app to run.")?;
            app.wait_for("active=CrossApk run_tabs=0 debug_tabs=0")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:toolbar.run-config.1", std::time::Duration::from_secs(1))?;
        }

        // Open dropdown and navigate by keyboard: Tab past Build trigger, run_config trigger,
        // Row 0 (select + run + more; debug skipped), and Row 1 select -> disabled Run+Debug
        // are skipped so Tab 7 lands straight on Row 1's More button without mutating active.
        app.press("id:toolbar.run_config")?;
        app.wait_for("id:toolbar.run-config.1")?;
        for _ in 0..7 {
            app.press_key("tab")?;
        }
        app.press_key("return")?;
        app.wait_for("id:toolbar.edit-config.1")?;
        app.press_key("return")?;
        app.wait_for("id:configuration-name")?;
        assert_eq!(
            app.screen().input_text("id:configuration-name")?,
            Some("CrossAab")
        );
        assert_eq!(saves.load(Ordering::Relaxed), 0);
        app.wait_for("active=CrossApk run_tabs=0 debug_tabs=0")?;

        // Edit CrossAab's target to runnable Android APK and save: inline Run enables reactively.
        app.press("Android APK")?;
        app.press("OK")?;
        app.wait_for_gone("id:configuration-name", std::time::Duration::from_secs(1))?;
        assert_eq!(saves.load(Ordering::Relaxed), 1);

        app.press("id:toolbar.run_config")?;
        app.wait_for("id:toolbar.run-config.1")?;
        assert!(app.screen().enabled("id:toolbar.run-config.1")?);
        assert!(!app.screen().enabled("id:toolbar.run-config.2")?);

        // Switching active config to CrossFramework disables top toolbar.run while Build stays enabled.
        app.press("CrossFramework")?;
        app.wait_for("active=CrossFramework run_tabs=0 debug_tabs=0")?;
        assert!(!app.screen().enabled("id:toolbar.run")?);
        assert!(app.screen().enabled("label:Build")?);
        assert_eq!(
            app.screen().view_style("id:toolbar.run")?.unwrap().opacity,
            0.4
        );
        app.hover("id:toolbar.run")?;
        app.wait_for("text:/Build only\\. Choose an Android APK or iOS app to run/")?;

        // Switching active config back to CrossApk re-enables top toolbar.run reactively.
        app.press("id:toolbar.run_config")?;
        app.wait_for("CrossApk")?;
        app.press("CrossApk")?;
        app.wait_for("active=CrossApk run_tabs=0 debug_tabs=0")?;
        assert!(app.screen().enabled("id:toolbar.run")?);
        assert_eq!(
            app.screen().view_style("id:toolbar.run")?.unwrap().opacity,
            1.0
        );
        Ok(())
    }

    #[test]
    fn row_more_actions_edit_and_delete_target_rows_without_switching_active() -> Result<(), String>
    {
        use open_deveco_core::{RunConfiguration, RunConfigurations};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        fn three_configs(
            root: &std::path::Path,
        ) -> (open_deveco_core::ProjectInfo, RunConfigurations) {
            let cfg = |name: &str| RunConfiguration {
                name: name.into(),
                module_name: "entry".into(),
                product_name: "default".into(),
                ability_name: "EntryAbility".into(),
                ..Default::default()
            };
            (
                arkui_x_test_project(root),
                RunConfigurations {
                    items: vec![cfg("HarmonyApp"), cfg("SecondConfig"), cfg("ThirdConfig")],
                    active: 0,
                },
            )
        }

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let saves = Arc::new(AtomicUsize::new(0));
            let mut services = crate::services::app_services();
            let _restore = RestoreConfigServices(services.clone());
            services.project = Arc::new(MockCrossConfigProject::new(saves.clone()));
            crate::services::set_app_services(services);

            #[component]
            fn RowMoreActionsHarness() -> impl IntoElement {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                crate::store::seed_plugin_editor();
                store::simulate(None, None);
                let root = std::env::temp_dir().join("open-deveco-test-row-more-actions");
                let (project, configs) = three_configs(&root);
                profiles::seed_profiles_for_test(project, configs);
                let arm_drop = signal(false);
                effect(move || {
                    if arm_drop.get() && profiles::delete_confirm_open() {
                        crate::projects::after_render(move || {
                            if !arm_drop.get_untracked() {
                                return;
                            }
                            arm_drop.set(false);
                            let root =
                                std::env::temp_dir().join("open-deveco-test-row-more-actions");
                            let mut cfg = three_configs(&root).1;
                            cfg.items.remove(1);
                            profiles::seed_profiles_for_test(arkui_x_test_project(&root), cfg);
                        });
                    }
                });
                view()
                    .w_full()
                    .flex_col()
                    .child(test_run_controls())
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(crate::controls::secondary_button("Simulate Run", || {
                                store::simulate(Some(Activity::Run), None);
                            }))
                            .child(crate::controls::secondary_button("Clear Sim", || {
                                store::simulate(None, None);
                            }))
                            .child(crate::controls::secondary_button(
                                "Reset Three Configs",
                                || {
                                    let root = std::env::temp_dir()
                                        .join("open-deveco-test-row-more-actions");
                                    profiles::seed_profiles_for_test(
                                        arkui_x_test_project(&root),
                                        three_configs(&root).1,
                                    );
                                },
                            ))
                            .child(crate::controls::secondary_button(
                                "Arm External Drop",
                                move || arm_drop.set(true),
                            )),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(text(|| format!("active={}", profiles::active_name())))
                            .child(text(|| format!("count={}", profiles::summaries().len()))),
                    )
                    .child(crate::windows::configurations::window())
                    .child(crate::windows::configurations::delete_dialog())
            }

            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<RowMoreActionsHarness>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1240.), px(780.));
            let mut app = Headless::start(config).expect("row more actions harness");
            let gone = std::time::Duration::from_secs(1);

            app.wait_for("id:toolbar.run_config")?;
            app.wait_for("active=HarmonyApp")?;
            app.wait_for("count=3")?;

            // Open dropdown and navigate to Row 1's More button via keyboard Tab -> Right arrow,
            // verify row header shows SecondConfig, then Escape cancels only the row submenu.
            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.more-config.1")?;
            for _ in 0..9 {
                app.press_key("tab")?;
            }
            app.press_key("right")?;
            app.wait_for("id:toolbar.edit-config.1")?;
            assert!(app.screen().texts().contains(&"SecondConfig"));
            assert!(app.screen().enabled("id:toolbar.edit-config.1")?);
            assert!(app.screen().enabled("id:toolbar.delete-config.1")?);
            app.press_key("escape")?;
            app.wait_for_gone("id:toolbar.edit-config.1", gone)?;
            assert!(
                app.screen()
                    .layout("id:toolbar.run_config.actions")?
                    .is_some()
            );
            app.wait_for("active=HarmonyApp")?;
            app.press_key("return")?;
            app.wait_for("id:toolbar.edit-config.1")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:toolbar.edit-config.1", gone)?;

            // Edit Row 1 (SecondConfig) without switching active HarmonyApp; Cancel leaves state untouched.
            app.press("id:toolbar.more-config.1")?;
            app.wait_for("id:toolbar.edit-config.1")?;
            app.press("id:toolbar.edit-config.1")?;
            app.wait_for("id:configuration-name")?;
            assert_eq!(
                app.screen().input_text("id:configuration-name")?,
                Some("SecondConfig")
            );
            app.wait_for("active=HarmonyApp")?;
            app.press("Cancel")?;
            app.wait_for_gone("id:configuration-name", gone)?;
            assert_eq!(saves.load(Ordering::Relaxed), 0);

            // Delete inactive Row 1 (SecondConfig) -> Cancel preserves count=3 and active=HarmonyApp.
            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.more-config.1")?;
            app.press("id:toolbar.more-config.1")?;
            app.wait_for("id:toolbar.delete-config.1")?;
            app.press("id:toolbar.delete-config.1")?;
            app.wait_for("id:run-config-delete-dialog")?;
            app.wait_for("Delete run configuration “SecondConfig”?")?;
            app.press("id:run-config.cancel-delete")?;
            app.wait_for_gone("id:run-config-delete-dialog", gone)?;
            assert_eq!(saves.load(Ordering::Relaxed), 0);
            app.wait_for("count=3")?;
            app.wait_for("active=HarmonyApp")?;

            // Confirmed Delete on Row 1 removes SecondConfig while keeping HarmonyApp active.
            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.more-config.1")?;
            app.press("id:toolbar.more-config.1")?;
            app.wait_for("id:toolbar.delete-config.1")?;
            app.press("id:toolbar.delete-config.1")?;
            app.wait_for("id:run-config.confirm-delete")?;
            app.press("id:run-config.confirm-delete")?;
            app.wait_for_gone("id:run-config-delete-dialog", gone)?;
            assert_eq!(saves.load(Ordering::Relaxed), 1);
            app.wait_for("count=2")?;
            app.wait_for("active=HarmonyApp")?;

            // Busy task disables row Delete with explicit reason while Edit remains enabled.
            app.press("Simulate Run")?;
            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.more-config.1")?;
            app.press("id:toolbar.more-config.1")?;
            app.wait_for("id:toolbar.delete-config.1")?;
            assert!(app.screen().enabled("id:toolbar.edit-config.1")?);
            assert!(!app.screen().enabled("id:toolbar.delete-config.1")?);
            app.wait_for("Stop the running task or debug session before deleting.")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:toolbar.edit-config.1", gone)?;
            app.press_key("escape")?;
            app.press("Clear Sim")?;

            // Delete Row 1 (now ThirdConfig) -> 1 remaining config keeps Edit enabled and disables Delete.
            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.more-config.1")?;
            app.press("id:toolbar.more-config.1")?;
            app.wait_for("id:toolbar.delete-config.1")?;
            app.press("id:toolbar.delete-config.1")?;
            app.wait_for("id:run-config.confirm-delete")?;
            app.press("id:run-config.confirm-delete")?;
            app.wait_for_gone("id:run-config-delete-dialog", gone)?;
            assert_eq!(saves.load(Ordering::Relaxed), 2);
            app.wait_for("count=1")?;
            app.wait_for("active=HarmonyApp")?;

            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.more-config.0")?;
            app.press("id:toolbar.more-config.0")?;
            app.wait_for("id:toolbar.delete-config.0")?;
            assert!(app.screen().enabled("id:toolbar.edit-config.0")?);
            assert!(!app.screen().enabled("id:toolbar.delete-config.0")?);
            app.wait_for("Keep at least one run configuration.")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:toolbar.edit-config.0", gone)?;
            app.press_key("escape")?;

            // Snapshot protection: if Row 1 (SecondConfig) is removed externally after confirmation opens,
            // confirming delete does not touch neighboring ThirdConfig.
            app.press("Reset Three Configs")?;
            app.wait_for("count=3")?;
            app.press("Arm External Drop")?;
            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.more-config.1")?;
            app.press("id:toolbar.more-config.1")?;
            app.wait_for("id:toolbar.delete-config.1")?;
            app.press("id:toolbar.delete-config.1")?;
            app.wait_for("id:run-config.confirm-delete")?;
            app.wait_for("count=2")?;
            app.press("id:run-config.confirm-delete")?;
            app.wait_for_gone("id:run-config-delete-dialog", gone)?;
            assert_eq!(saves.load(Ordering::Relaxed), 2);
            app.wait_for("count=2")?;
            app.wait_for("active=HarmonyApp")?;
        }
        Ok(())
    }

    #[test]
    fn row_more_actions_pin_and_unpin_persist_without_switching_active_or_leaking()
    -> Result<(), String> {
        use open_deveco_core::{RunConfiguration, RunConfigurations};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        fn three_configs(
            root: &std::path::Path,
        ) -> (open_deveco_core::ProjectInfo, RunConfigurations) {
            let cfg = |name: &str| RunConfiguration {
                name: name.into(),
                module_name: "entry".into(),
                product_name: "default".into(),
                ability_name: "EntryAbility".into(),
                ..Default::default()
            };
            (
                arkui_x_test_project(root),
                RunConfigurations {
                    items: vec![cfg("HarmonyApp"), cfg("SecondConfig"), cfg("ThirdConfig")],
                    active: 0,
                },
            )
        }

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let saves = Arc::new(AtomicUsize::new(0));
            let mut services = crate::services::app_services();
            let _restore = RestoreConfigServices(services.clone());
            services.project = Arc::new(MockCrossConfigProject::new(saves.clone()));
            crate::services::set_app_services(services);

            #[component]
            fn RowPinActionsHarness() -> impl IntoElement {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                crate::store::seed_plugin_editor();
                store::simulate(None, None);
                let root = std::env::temp_dir().join("open-deveco-test-row-pin-actions");
                let (project, configs) = three_configs(&root);
                profiles::seed_profiles_for_test(project, configs);
                view()
                    .w_full()
                    .flex_col()
                    .child(test_run_controls())
                    .child(view().flex_row().items_center().gap_1().child(
                        crate::controls::secondary_button("Reload Saved Configs", || {
                            let root =
                                std::env::temp_dir().join("open-deveco-test-row-pin-actions");
                            let project = arkui_x_test_project(&root);
                            let blank = three_configs(&root).1;
                            profiles::seed_profiles_for_test(project.clone(), blank);
                            if let Ok(Some(reloaded)) = crate::services::app_services()
                                .project
                                .load_run_configurations(&root)
                            {
                                profiles::seed_profiles_for_test(project, reloaded);
                            }
                        }),
                    ))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(text(|| format!("active={}", profiles::active_name())))
                            .child(text(|| {
                                let pinned = profiles::summaries()
                                    .into_iter()
                                    .filter(|c| c.pinned)
                                    .map(|c| c.name)
                                    .collect::<Vec<_>>()
                                    .join(",");
                                format!("pinned=[{pinned}]")
                            }))
                            .child(text(|| {
                                format!(
                                    "run_tabs={} debug_tabs={}",
                                    store::run_output::tabs().len(),
                                    store::debug_sessions::tabs().len()
                                )
                            })),
                    )
                    .child(crate::windows::configurations::window())
                    .child(crate::windows::configurations::delete_dialog())
            }

            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<RowPinActionsHarness>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1240.), px(780.));
            let mut app = Headless::start(config).expect("row pin actions harness");
            let gone = std::time::Duration::from_secs(1);

            app.wait_for("id:toolbar.run_config")?;
            app.wait_for("active=HarmonyApp")?;
            app.wait_for("pinned=[]")?;
            app.wait_for("run_tabs=0 debug_tabs=0")?;

            // Keyboard Tab to inactive ThirdConfig's More menu -> Right opens it -> Escape cancels
            // only the submenu without closing the dropdown, running, or switching active config.
            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.more-config.2")?;
            assert!(
                app.screen()
                    .layout("id:toolbar.run_config.pinned")?
                    .is_none()
            );
            for _ in 0..13 {
                app.press_key("tab")?;
            }
            app.press_key("right")?;
            app.wait_for("id:toolbar.pin-config.2")?;
            app.wait_for("Pin")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:toolbar.pin-config.2", gone)?;
            assert!(
                app.screen()
                    .layout("id:toolbar.run_config.actions")?
                    .is_some()
            );
            app.wait_for("active=HarmonyApp")?;
            app.wait_for("pinned=[]")?;
            app.wait_for("run_tabs=0 debug_tabs=0")?;

            // Return re-opens Row 2's More menu -> Down + Return toggles Pin on ThirdConfig.
            app.press_key("return")?;
            app.wait_for("id:toolbar.pin-config.2")?;
            app.press_key("down")?;
            app.press_key("return")?;
            app.wait_for_gone("id:toolbar.run_config.actions", gone)?;
            app.wait_for("pinned=[ThirdConfig]")?;
            app.wait_for("active=HarmonyApp")?;
            app.wait_for("run_tabs=0 debug_tabs=0")?;
            assert_eq!(saves.load(Ordering::Relaxed), 1);

            // Simulate project reload and reopen dropdown -> Pinned group places ThirdConfig above
            // active HarmonyApp with distinct indicators and Unpin label on its row More menu.
            app.press("Reload Saved Configs")?;
            app.wait_for("pinned=[ThirdConfig]")?;
            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.run_config.pinned")?;
            app.wait_for("id:toolbar.pinned-config.2")?;
            app.wait_for("id:toolbar.active-config.0")?;
            let pinned_pos = app
                .screen()
                .layout("id:toolbar.pinned-config.2")?
                .unwrap()
                .bounds;
            let active_pos = app
                .screen()
                .layout("id:toolbar.active-config.0")?
                .unwrap()
                .bounds;
            assert!(pinned_pos.origin.y < active_pos.origin.y);

            app.press("id:toolbar.more-config.2")?;
            app.wait_for("id:toolbar.pin-config.2")?;
            app.wait_for("Unpin")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:toolbar.pin-config.2", gone)?;

            // Pinning active HarmonyApp displays both active checkmark and pinned badge separately.
            app.press("id:toolbar.more-config.0")?;
            app.wait_for("id:toolbar.pin-config.0")?;
            app.press("id:toolbar.pin-config.0")?;
            app.wait_for_gone("id:toolbar.run_config.actions", gone)?;
            app.wait_for("pinned=[HarmonyApp,ThirdConfig]")?;
            app.wait_for("active=HarmonyApp")?;

            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.active-config.0")?;
            app.wait_for("id:toolbar.pinned-config.0")?;
            let check_layout = app.screen().layout("id:toolbar.active-config.0")?.unwrap();
            let badge_layout = app.screen().layout("id:toolbar.pinned-config.0")?.unwrap();
            assert!(!check_layout.clipped);
            assert!(!badge_layout.clipped);
            assert!(
                check_layout.bounds.origin.x + check_layout.bounds.size.width
                    <= badge_layout.bounds.origin.x
            );

            // Deleting unpinned SecondConfig keeps HarmonyApp and ThirdConfig (now index 1) pinned.
            app.press("id:toolbar.more-config.1")?;
            app.wait_for("id:toolbar.delete-config.1")?;
            app.press("id:toolbar.delete-config.1")?;
            app.wait_for("id:run-config.confirm-delete")?;
            app.press("id:run-config.confirm-delete")?;
            app.wait_for_gone("id:run-config-delete-dialog", gone)?;
            app.wait_for("pinned=[HarmonyApp,ThirdConfig]")?;
            app.wait_for("active=HarmonyApp")?;

            // Unpinning all removes the Pinned section cleanly.
            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.more-config.1")?;
            app.press("id:toolbar.more-config.1")?;
            app.wait_for("id:toolbar.pin-config.1")?;
            app.press("id:toolbar.pin-config.1")?;
            app.wait_for("pinned=[HarmonyApp]")?;

            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.more-config.0")?;
            app.press("id:toolbar.more-config.0")?;
            app.wait_for("id:toolbar.pin-config.0")?;
            app.press("id:toolbar.pin-config.0")?;
            app.wait_for("pinned=[]")?;

            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.more-config.0")?;
            assert!(
                app.screen()
                    .layout("id:toolbar.run_config.pinned")?
                    .is_none()
            );
            assert!(app.screen().layout("id:toolbar.pinned-config.0")?.is_none());
        }
        Ok(())
    }

    #[test]
    fn run_config_dropdown_arrow_navigation_skips_disabled_and_returns_layered()
    -> Result<(), String> {
        use open_deveco_core::{RunConfiguration, RunConfigurations, arkui_x::ArkUiXTarget};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let saves = Arc::new(AtomicUsize::new(0));
            let mut services = crate::services::app_services();
            let _restore = RestoreConfigServices(services.clone());
            services.project = Arc::new(MockCrossConfigProject::new(Arc::clone(&saves)));
            crate::services::set_app_services(services);

            #[component]
            fn ArrowNavHarness() -> impl IntoElement {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                crate::store::seed_plugin_editor();
                store::simulate(None, None);
                let root = std::env::temp_dir().join("open-deveco-test-arrow-nav");
                profiles::seed_profiles_for_test(
                    arkui_x_test_project(&root),
                    RunConfigurations {
                        items: vec![
                            RunConfiguration {
                                name: "HarmonyApp".into(),
                                module_name: "entry".into(),
                                target: BuildTarget::Hap,
                                ..Default::default()
                            },
                            RunConfiguration {
                                name: "CrossAndroid".into(),
                                module_name: "entry".into(),
                                target: BuildTarget::ArkUiX(ArkUiXTarget::AndroidApk),
                                ..Default::default()
                            },
                            RunConfiguration {
                                name: "CrossFramework".into(),
                                module_name: "entry".into(),
                                target: BuildTarget::ArkUiX(ArkUiXTarget::AndroidAab),
                                ..Default::default()
                            },
                        ],
                        active: 0,
                    },
                );
                view()
                    .size_full()
                    .flex_col()
                    .child(test_run_controls())
                    .child(text(|| {
                        format!(
                            "active={} run_tabs={} debug_tabs={}",
                            store::selected_module_label(),
                            store::run_output::tabs().len(),
                            store::debug_sessions::tabs().len()
                        )
                    }))
            }

            let mut config = EngineConfig::new(nsh_testing::windowed_root::<ArrowNavHarness>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1240.), px(760.));
            let mut app = Headless::start(config).expect("arrow nav harness");
            let gone = std::time::Duration::from_secs(1);

            app.wait_for("id:toolbar.run_config")?;
            app.wait_for("active=HarmonyApp run_tabs=0 debug_tabs=0")?;

            // Open Run Configuration dropdown purely via keyboard (Tab -> Down).
            app.press_key("tab")?;
            app.press_key("down")?;
            app.wait_for("id:toolbar.run_config.actions")?;
            app.wait_for("id:toolbar.row-config.2")?;

            let run0_idle = app
                .screen()
                .view_style("id:toolbar.run-config.0")?
                .unwrap()
                .background_color;
            let debug0_idle = app
                .screen()
                .view_style("id:toolbar.debug-config.0")?
                .unwrap()
                .background_color;
            let more0_idle = app
                .screen()
                .view_style("id:toolbar.more-config.0")?
                .unwrap()
                .background_color;
            let row1_idle = app
                .screen()
                .view_style("id:toolbar.row-config.1")?
                .unwrap()
                .background_color;
            let row2_idle = app
                .screen()
                .view_style("id:toolbar.row-config.2")?
                .unwrap()
                .background_color;

            // Left at row start keeps focus in place without launching or switching active.
            app.press_key("left")?;
            app.wait_for("active=HarmonyApp run_tabs=0 debug_tabs=0")?;

            // Step Right along enabled Row 0 inline buttons: Select -> Run -> Debug -> More.
            app.press_key("right")?;
            assert_ne!(
                app.screen()
                    .view_style("id:toolbar.run-config.0")?
                    .unwrap()
                    .background_color,
                run0_idle
            );
            app.press_key("right")?;
            assert_eq!(
                app.screen()
                    .view_style("id:toolbar.run-config.0")?
                    .unwrap()
                    .background_color,
                run0_idle
            );
            assert_ne!(
                app.screen()
                    .view_style("id:toolbar.debug-config.0")?
                    .unwrap()
                    .background_color,
                debug0_idle
            );
            app.press_key("right")?;
            assert_eq!(
                app.screen()
                    .view_style("id:toolbar.debug-config.0")?
                    .unwrap()
                    .background_color,
                debug0_idle
            );
            assert_ne!(
                app.screen()
                    .view_style("id:toolbar.more-config.0")?
                    .unwrap()
                    .background_color,
                more0_idle
            );

            // Stepping back with Left walks More -> Debug -> Run -> Select.
            app.press_key("left")?;
            assert_ne!(
                app.screen()
                    .view_style("id:toolbar.debug-config.0")?
                    .unwrap()
                    .background_color,
                debug0_idle
            );
            app.press_key("left")?;
            assert_ne!(
                app.screen()
                    .view_style("id:toolbar.run-config.0")?
                    .unwrap()
                    .background_color,
                run0_idle
            );
            app.press_key("left")?;
            assert_eq!(
                app.screen()
                    .view_style("id:toolbar.run-config.0")?
                    .unwrap()
                    .background_color,
                run0_idle
            );

            // Down highlights Row 1 (CrossAndroid) without switching active HarmonyApp.
            app.press_key("down")?;
            let row1_focused = app
                .screen()
                .view_style("id:toolbar.row-config.1")?
                .unwrap()
                .background_color;
            assert_ne!(row1_focused, row1_idle);

            // On Row 1 (Run enabled, Debug disabled): Right reaches Run, then skips Debug to More.
            let run1_idle = app
                .screen()
                .view_style("id:toolbar.run-config.1")?
                .unwrap()
                .background_color;
            let more1_idle = app
                .screen()
                .view_style("id:toolbar.more-config.1")?
                .unwrap()
                .background_color;
            app.press_key("right")?;
            assert_ne!(
                app.screen()
                    .view_style("id:toolbar.run-config.1")?
                    .unwrap()
                    .background_color,
                run1_idle
            );
            app.press_key("right")?;
            assert_ne!(
                app.screen()
                    .view_style("id:toolbar.more-config.1")?
                    .unwrap()
                    .background_color,
                more1_idle
            );
            assert_eq!(
                app.screen()
                    .view_style("id:toolbar.row-config.1")?
                    .unwrap()
                    .background_color,
                row1_focused
            );
            // Left skips disabled Debug back to Run.
            app.press_key("left")?;
            assert_ne!(
                app.screen()
                    .view_style("id:toolbar.run-config.1")?
                    .unwrap()
                    .background_color,
                run1_idle
            );

            // Down highlights Row 2 (CrossFramework, Run+Debug disabled); Right jumps straight to More.
            app.press_key("down")?;
            let row2_focused = app
                .screen()
                .view_style("id:toolbar.row-config.2")?
                .unwrap()
                .background_color;
            assert_ne!(row2_focused, row2_idle);
            let more2_idle = app
                .screen()
                .view_style("id:toolbar.more-config.2")?
                .unwrap()
                .background_color;
            app.press_key("right")?;
            assert_ne!(
                app.screen()
                    .view_style("id:toolbar.more-config.2")?
                    .unwrap()
                    .background_color,
                more2_idle
            );

            // Right on More opens submenu; Esc closes only submenu returning to originating row More.
            app.press_key("right")?;
            app.wait_for("id:toolbar.edit-config.2")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:toolbar.edit-config.2", gone)?;
            assert!(
                app.screen()
                    .layout("id:toolbar.run_config.actions")?
                    .is_some()
            );
            assert_ne!(
                app.screen()
                    .view_style("id:toolbar.more-config.2")?
                    .unwrap()
                    .background_color,
                more2_idle
            );

            // Re-open submenu via Return, step Down to Pin, close with Left -> stays on More.
            app.press_key("return")?;
            app.wait_for("id:toolbar.pin-config.2")?;
            app.press_key("down")?;
            app.press_key("left")?;
            app.wait_for_gone("id:toolbar.pin-config.2", gone)?;
            assert!(
                app.screen()
                    .layout("id:toolbar.run_config.actions")?
                    .is_some()
            );

            // Moving focus across rows & inline buttons never mutated active or started tasks.
            app.wait_for("active=HarmonyApp run_tabs=0 debug_tabs=0")?;
            assert_eq!(saves.load(Ordering::Relaxed), 0);

            // Second Escape closes the parent dropdown and restores keyboard focus to toolbar.run_config.
            app.press_key("escape")?;
            app.wait_for_gone("id:toolbar.run_config.actions", gone)?;
            app.press_key("down")?;
            app.wait_for("id:toolbar.run_config.actions")?;

            // Explicit Return on focused inline Run launches and activates Row 1 (CrossAndroid).
            app.press_key("down")?;
            app.press_key("right")?;
            app.press_key("return")?;
            app.wait_for_gone("id:toolbar.run_config.actions", gone)?;
            app.wait_for("active=CrossAndroid run_tabs=1 debug_tabs=0")?;

            // Re-open with Down (lands on active Row 1), step Down to Row 2 Select, Space switches active config.
            app.press_key("down")?;
            app.wait_for("id:toolbar.run_config.actions")?;
            app.press_key("down")?;
            app.press_key("space")?;
            app.wait_for_gone("id:toolbar.run_config.actions", gone)?;
            app.wait_for("active=CrossFramework run_tabs=1 debug_tabs=0")?;
        }
        Ok(())
    }

    #[test]
    fn run_config_dropdown_arrow_navigation_reveals_long_list_rows() -> Result<(), String> {
        use open_deveco_core::{RunConfiguration, RunConfigurations};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        for scheme in [
            nsh_core::platform::ColorScheme::Light,
            nsh_core::platform::ColorScheme::Dark,
        ] {
            let saves = Arc::new(AtomicUsize::new(0));
            let mut services = crate::services::app_services();
            let _restore = RestoreConfigServices(services.clone());
            services.project = Arc::new(MockCrossConfigProject::new(Arc::clone(&saves)));
            crate::services::set_app_services(services);

            #[component]
            fn LongListHarness() -> impl IntoElement {
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(LanguageOption::En);
                crate::store::seed_plugin_editor();
                store::simulate(None, None);
                let root = std::env::temp_dir().join("open-deveco-test-arrow-scroll");
                let items: Vec<RunConfiguration> = (0..14)
                    .map(|idx| RunConfiguration {
                        name: format!("Config{idx:02}"),
                        module_name: "entry".into(),
                        target: BuildTarget::Hap,
                        pinned: idx == 13,
                        ..Default::default()
                    })
                    .collect();
                profiles::seed_profiles_for_test(
                    arkui_x_test_project(&root),
                    RunConfigurations { items, active: 0 },
                );
                view()
                    .size_full()
                    .flex_col()
                    .child(test_run_controls())
                    .child(text(|| {
                        format!(
                            "active={} run_tabs={} debug_tabs={}",
                            store::selected_module_label(),
                            store::run_output::tabs().len(),
                            store::debug_sessions::tabs().len()
                        )
                    }))
            }

            let mut config = EngineConfig::new(nsh_testing::windowed_root::<LongListHarness>());
            config.environment.os = Os::MacOs;
            config.environment.color_scheme = scheme;
            config.viewport = Size::new(px(1240.), px(420.));
            let mut app = Headless::start(config).expect("long list harness");

            app.wait_for("id:toolbar.run_config")?;
            app.wait_for("active=Config00 run_tabs=0 debug_tabs=0")?;

            app.press_key("tab")?;
            app.press_key("down")?;
            app.wait_for("id:toolbar.run_config.actions")?;
            app.wait_for("id:toolbar.row-config.12")?;

            let container = app
                .screen()
                .layout("id:toolbar.run_config.actions")?
                .unwrap();
            let bottom_before = app.screen().layout("id:toolbar.row-config.12")?.unwrap();
            assert!(
                bottom_before.clipped
                    || bottom_before.bounds.origin.y + bottom_before.bounds.size.height
                        > container.bounds.origin.y + container.bounds.size.height
            );

            // Navigate to the bottom-most row using Down arrow steps without mutating active.
            for _ in 0..12 {
                app.press_key("down")?;
            }
            app.wait_for("active=Config00 run_tabs=0 debug_tabs=0")?;

            let container = app
                .screen()
                .layout("id:toolbar.run_config.actions")?
                .unwrap();
            let bottom_after = app.screen().layout("id:toolbar.row-config.12")?.unwrap();
            assert!(!bottom_after.clipped);
            assert!(bottom_after.bounds.origin.y >= container.bounds.origin.y);
            assert!(
                bottom_after.bounds.origin.y + bottom_after.bounds.size.height
                    <= container.bounds.origin.y + container.bounds.size.height + px(1.)
            );

            // Moving back to top via Home reveals the pinned top row again.
            app.press_key("home")?;
            let container = app
                .screen()
                .layout("id:toolbar.run_config.actions")?
                .unwrap();
            let top_after = app.screen().layout("id:toolbar.row-config.13")?.unwrap();
            assert!(!top_after.clipped);
            assert!(top_after.bounds.origin.y >= container.bounds.origin.y);
            assert!(
                top_after.bounds.origin.y + top_after.bounds.size.height
                    <= container.bounds.origin.y + container.bounds.size.height + px(1.)
            );
            assert_eq!(saves.load(Ordering::Relaxed), 0);
        }
        Ok(())
    }

    #[derive(Clone, Default)]
    struct SharedStatusBarPrefs {
        inner: std::sync::Arc<std::sync::Mutex<StatusBarPrefState>>,
    }

    #[derive(Default)]
    struct StatusBarPrefState {
        initial: open_deveco_core::IdePreferences,
        saved: Vec<(bool, open_deveco_core::BreadcrumbPosition)>,
        saved_toolbar: Vec<bool>,
        saved_compact: Vec<bool>,
        run_configs: Option<open_deveco_core::RunConfigurations>,
    }

    struct StatusBarPrefProject {
        base: std::sync::Arc<dyn open_deveco_core::ProjectService>,
        prefs: SharedStatusBarPrefs,
    }

    impl open_deveco_core::ProjectService for StatusBarPrefProject {
        fn name(&self) -> &'static str {
            "status-bar-pref-project"
        }
        fn detect_project(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            self.base.detect_project(root)
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            self.base.list_recent_projects()
        }
        fn save_recent_project(
            &self,
            project: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.save_recent_project(project)
        }
        fn list_project_files(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            self.base.list_project_files(root)
        }
        fn read_project_file(
            &self,
            path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<String> {
            self.base.read_project_file(path)
        }
        fn write_project_file(
            &self,
            path: &std::path::Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.write_project_file(path, content)
        }
        fn rename_project_file(
            &self,
            from: &std::path::Path,
            to: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.rename_project_file(from, to)
        }
        fn create_project_entry(
            &self,
            root: &std::path::Path,
            path: &std::path::Path,
            dir: bool,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.create_project_entry(root, path, dir)
        }
        fn delete_project_entry(
            &self,
            root: &std::path::Path,
            path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.delete_project_entry(root, path)
        }
        fn index_resources(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            self.base.index_resources(root)
        }
        fn extract_outline(
            &self,
            path: &std::path::Path,
            source: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            self.base.extract_outline(path, source)
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            self.base.load_toolchain_settings()
        }
        fn save_toolchain_settings(
            &self,
            settings: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.save_toolchain_settings(settings)
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            self.base.load_ui_locale()
        }
        fn save_ui_locale(&self, locale: Option<&str>) -> open_deveco_core::CoreResult<()> {
            self.base.save_ui_locale(locale)
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            self.base.load_log_level()
        }
        fn save_log_level(
            &self,
            level: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.save_log_level(level)
        }
        fn load_preferences(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::IdePreferences> {
            Ok(self.prefs.inner.lock().unwrap().initial.clone())
        }
        fn save_preferences(
            &self,
            prefs: &open_deveco_core::IdePreferences,
        ) -> open_deveco_core::CoreResult<()> {
            let mut guard = self.prefs.inner.lock().unwrap();
            guard.initial = prefs.clone();
            guard.saved.push((prefs.status_bar, prefs.breadcrumbs));
            guard.saved_toolbar.push(prefs.toolbar);
            guard.saved_compact.push(prefs.compact_mode);
            Ok(())
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            self.base.detect_toolchain_settings()
        }
        fn watch_workspace(&self, root: &std::path::Path) -> open_deveco_core::CoreResult<()> {
            self.base.watch_workspace(root)
        }
        fn take_workspace_changed(&self) -> bool {
            self.base.take_workspace_changed()
        }
        fn resolve_resource(
            &self,
            root: &std::path::Path,
            expr: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            self.base.resolve_resource(root, expr)
        }
        fn load_run_configurations(
            &self,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Option<open_deveco_core::RunConfigurations>> {
            Ok(self.prefs.inner.lock().unwrap().run_configs.clone())
        }
        fn save_run_configurations(
            &self,
            _: &std::path::Path,
            profiles: &open_deveco_core::RunConfigurations,
        ) -> open_deveco_core::CoreResult<()> {
            self.prefs.inner.lock().unwrap().run_configs = Some(profiles.clone());
            Ok(())
        }
    }

    static STATUS_BAR_CTX: std::sync::Mutex<
        Option<(u64, crate::Appearance, SharedStatusBarPrefs)>,
    > = std::sync::Mutex::new(None);

    #[component]
    fn StatusBarWorkspaceHarness() -> impl IntoElement {
        let (window_id, appearance, prefs) = STATUS_BAR_CTX.lock().unwrap().clone().unwrap();
        let mut services = crate::services::test_services();
        services.project = std::sync::Arc::new(StatusBarPrefProject {
            base: services.project.clone(),
            prefs,
        });
        crate::projects::mount_test_panel(
            window_id,
            "status-bar-workspace",
            std::path::PathBuf::from("status-bar-demo"),
            services,
            appearance,
            || {
                crate::plugins::initialize();
                crate::workbench::apply_keymap(Default::default());
                crate::workbench::bind(false);
                store::seed_plugin_editor_arkts("const alpha = 1;\n\tconst beta = 2;\n");
                store::set_ui_language(LanguageOption::En);
                store::toggle_bottom_panel();
                let probe = |key: &'static str, value: fn() -> String| {
                    text(move || format!("{key}={}", value()))
                };
                view()
                    .relative()
                    .size_full()
                    .flex_col()
                    .child(crate::theme::display::attach())
                    .child(
                        view()
                            .w_full()
                            .flex_shrink_0()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_0p5()
                            .child(probe("sb-visible", || {
                                store::status_bar_visible().to_string()
                            }))
                            .child(probe("sb-pref", || {
                                store::status_bar_preference().to_string()
                            }))
                            .child(probe("df-mode", || store::distraction_free().to_string()))
                            .child(probe("sb-enabled", || {
                                (crate::workbench::action("menu.status_bar").enabled)().to_string()
                            }))
                            .child(probe("nav-pos", || {
                                format!("{:?}", store::breadcrumbs::position())
                            }))
                            .child(probe("lang-widget", || {
                                crate::editor::status::widget_visible(
                                    crate::editor::status::StatusWidget::Language,
                                )
                                .to_string()
                            }))
                            .child(probe("presentation-mode", || {
                                store::presentation_mode_active().to_string()
                            }))
                            .child(
                                crate::controls::secondary_button("Nav", || {
                                    store::breadcrumbs::set_position(
                                        crate::store::breadcrumbs::Position::Bottom,
                                    );
                                })
                                .test_id("sb.nav_bottom"),
                            )
                            .child(
                                crate::controls::secondary_button("Jump", || {
                                    store::navigation::jump(2, 5);
                                    store::format::set_indent(Some((4, false)));
                                })
                                .test_id("sb.move_caret"),
                            ),
                    )
                    .child(
                        view()
                            .flex_1()
                            .w_full()
                            .min_h(px(0.))
                            .child(workspace_shell()),
                    )
                    .child(crate::plugins::plugin_window())
            },
        )
    }

    fn find_bottom_horizontal_splitter(app: &Headless) -> Result<String, String> {
        let screen = app.screen();
        for index in 0..screen.count("role:adjustable")? {
            let selector = format!("role:adjustable >> nth={index}");
            let Some(handle) = screen.layout(&selector)? else {
                continue;
            };
            let b = handle.bounds;
            if b.size.height < px(20.) && b.size.width > px(100.) {
                return Ok(selector);
            }
        }
        Err("missing horizontal bottom splitter".into())
    }

    #[test]
    fn status_bar_appearance_toggle_reclaims_space_preserves_state_and_supports_keyboard_palette()
    -> Result<(), String> {
        let timeout = Duration::from_secs(1);
        for (idx, appearance) in [crate::Appearance::Light, crate::Appearance::Dark]
            .into_iter()
            .enumerate()
        {
            let shared = SharedStatusBarPrefs::default();
            *STATUS_BAR_CTX.lock().unwrap() = Some((4070 + idx as u64, appearance, shared.clone()));
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<StatusBarWorkspaceHarness>());
            config.environment.os = Os::Linux;
            config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            config.viewport = Size::new(px(1400.), px(900.));
            let mut app = Headless::start(config).expect("status bar workspace");

            app.wait_for("id:workspace-footer")?;
            app.wait_for("id:workspace-left")?;
            app.wait_for("id:workspace-dock")?;
            app.wait_for("id:status-position >> 1:1")?;
            app.wait_for("id:status-encoding >> UTF-8")?;
            app.wait_for("id:status-ending >> LF")?;
            app.wait_for("sb-visible=true")?;

            // Customize Navigation Bar position & a Status Bar widget before hiding.
            app.press("id:sb.nav_bottom")?;
            app.wait_for("nav-pos=Bottom")?;
            app.press("id:status-customize")?;
            app.wait_for("Language mode")?;
            app.press("Language mode")?;
            app.wait_for("lang-widget=false")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:status-language", timeout)?;

            let editor_before = app.screen().layout("id:workspace-editor")?.unwrap().bounds;
            let dock_before = app.screen().layout("id:workspace-dock")?.unwrap().bounds;

            // Toggle Status Bar off via View -> Appearance -> Status Bar.
            presentation_menu(&mut app, "Status Bar")?;
            app.wait_for_gone("id:workspace-footer", timeout)?;
            app.wait_for("sb-visible=false")?;
            app.wait_for("sb-pref=false")?;
            app.wait_for("df-mode=false")?;
            app.wait_for("nav-pos=Bottom")?;
            assert_eq!(
                shared.inner.lock().unwrap().saved,
                vec![
                    (true, open_deveco_core::BreadcrumbPosition::Bottom),
                    (false, open_deveco_core::BreadcrumbPosition::Bottom),
                ]
            );

            // Escape inside View -> Appearance cancels cleanly without changing visibility.
            app.press("Main Menu")?;
            app.press("View")?;
            app.press("Appearance")?;
            app.wait_for("Status Bar")?;
            app.press_key("escape")?;
            app.wait_for_gone("Status Bar", timeout)?;
            app.wait_for("sb-visible=false")?;
            assert!(app.screen().layout("id:workspace-footer")?.is_none());

            // Left sidebar & bottom dock remain mounted (not Distraction Free Mode),
            // and the editor/center area reclaims vertical height.
            app.wait_for("id:workspace-left")?;
            app.wait_for("id:workspace-dock")?;
            let editor_hidden = app.screen().layout("id:workspace-editor")?.unwrap().bounds;
            assert!(
                editor_hidden.size.height > editor_before.size.height,
                "expected editor height {} to exceed {}",
                editor_hidden.size.height.0,
                editor_before.size.height.0
            );

            // Resizing the bottom tool window remains fully functional while Status Bar is hidden.
            let splitter = find_bottom_horizontal_splitter(&app)?;
            app.drag(
                &splitter,
                nsh_core::geometry::point(px(0.), px(-40.)),
                Default::default(),
            )?;
            let dock_resized = app.screen().layout("id:workspace-dock")?.unwrap().bounds;
            assert!(
                dock_resized.size.height > dock_before.size.height,
                "expected resized dock height {} > {}",
                dock_resized.size.height.0,
                dock_before.size.height.0
            );

            // Update cursor position and indent while Status Bar is hidden.
            app.press("id:sb.move_caret")?;

            // Open Action Palette via Main Menu -> Help -> Find Action…, search "Status Bar", then Escape cancels
            // without showing the Status Bar.
            app.press("Main Menu")?;
            app.press("Help")?;
            app.press("Find Action…")?;
            app.wait_for("id:workbench.query")?;
            app.type_text("id:workbench.query", "Status Bar")?;
            app.wait_for("id:workbench.result-0 >> Status Bar")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:workbench.query", timeout)?;
            app.wait_for("sb-visible=false")?;
            assert!(app.screen().layout("id:workspace-footer")?.is_none());

            // Reopen Action Palette and press Enter to restore Status Bar; live cursor line/col,
            // encoding, line ending, indentation, widget toggles, and nav bar position render accurately.
            app.press("Main Menu")?;
            app.press("Help")?;
            app.press("Find Action…")?;
            app.wait_for("id:workbench.query")?;
            app.type_text("id:workbench.query", "Status Bar")?;
            app.wait_for("id:workbench.result-0 >> Status Bar")?;
            app.press_key("enter")?;
            app.wait_for_gone("id:workbench.query", timeout)?;
            app.wait_for("id:workspace-footer")?;
            app.wait_for("sb-visible=true")?;
            app.wait_for("sb-pref=true")?;
            app.wait_for("id:status-position >> 2:5")?;
            app.wait_for("id:status-encoding >> UTF-8")?;
            app.wait_for("id:status-ending >> LF")?;
            app.wait_for("id:status-indent >> Tab width 4")?;
            app.wait_for("nav-pos=Bottom")?;
            app.wait_for("lang-widget=false")?;
            assert!(app.screen().layout("id:status-language")?.is_none());
            assert_eq!(
                shared.inner.lock().unwrap().saved,
                vec![
                    (true, open_deveco_core::BreadcrumbPosition::Bottom),
                    (false, open_deveco_core::BreadcrumbPosition::Bottom),
                    (true, open_deveco_core::BreadcrumbPosition::Bottom),
                ]
            );

            // Turn Status Bar OFF, enter Presentation Mode (where toggle is disabled), then exit via Escape:
            // Status Bar must stay hidden because user preference is preserved.
            presentation_menu(&mut app, "Status Bar")?;
            app.wait_for_gone("id:workspace-footer", timeout)?;
            app.press_key("ctrl+alt+shift+p")?;
            app.wait_for("presentation-mode=true")?;
            app.wait_for("sb-enabled=false")?;
            app.wait_for_gone("id:workspace-left", timeout)?;
            app.wait_for_gone("id:workspace-footer", timeout)?;
            app.press_key("escape")?;
            app.wait_for("presentation-mode=false")?;
            app.wait_for("sb-enabled=true")?;
            app.wait_for("id:workspace-left")?;
            app.wait_for("sb-pref=false")?;
            app.wait_for("sb-visible=false")?;
            assert!(app.screen().layout("id:workspace-footer")?.is_none());
        }

        // Verify persisted preference (`status_bar: false`) keeps Status Bar hidden on reopen.
        let persisted = SharedStatusBarPrefs::default();
        persisted.inner.lock().unwrap().initial.status_bar = false;
        *STATUS_BAR_CTX.lock().unwrap() = Some((4079, crate::Appearance::Dark, persisted.clone()));
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<StatusBarWorkspaceHarness>());
        config.environment.os = Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1400.), px(900.));
        let mut app = Headless::start(config).expect("persisted hidden status bar");
        app.wait_for("id:workspace-left")?;
        app.wait_for("sb-pref=false")?;
        app.wait_for("sb-visible=false")?;
        assert!(app.screen().layout("id:workspace-footer")?.is_none());
        presentation_menu(&mut app, "Status Bar")?;
        app.wait_for("id:workspace-footer")?;
        app.wait_for("sb-visible=true")?;
        assert_eq!(
            persisted.inner.lock().unwrap().saved,
            vec![(true, open_deveco_core::BreadcrumbPosition::Top)]
        );
        Ok(())
    }

    struct ToolbarDeviceService {
        devices: Vec<open_deveco_core::DeviceInfo>,
    }

    impl open_deveco_core::DeviceService for ToolbarDeviceService {
        fn name(&self) -> &'static str {
            "toolbar-appearance-device"
        }

        fn list_devices(&self) -> open_deveco_core::CoreResult<Vec<open_deveco_core::DeviceInfo>> {
            Ok(self.devices.clone())
        }

        fn install_package(
            &self,
            _: &str,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
    }

    static TOOLBAR_CTX: std::sync::Mutex<Option<(u64, crate::Appearance, SharedStatusBarPrefs)>> =
        std::sync::Mutex::new(None);

    #[component]
    fn ToolbarWorkspaceHarness() -> impl IntoElement {
        let (window_id, appearance, prefs) = TOOLBAR_CTX.lock().unwrap().clone().unwrap();
        let mut services = crate::services::test_services();
        services.project = std::sync::Arc::new(StatusBarPrefProject {
            base: services.project.clone(),
            prefs,
        });
        services.device = std::sync::Arc::new(ToolbarDeviceService {
            devices: vec![
                open_deveco_core::DeviceInfo {
                    id: "dev-1".into(),
                    name: "MatePhone".into(),
                    is_emulator: false,
                    state: open_deveco_core::DeviceState::Online,
                },
                open_deveco_core::DeviceInfo {
                    id: "dev-2".into(),
                    name: "NovaPhone".into(),
                    is_emulator: false,
                    state: open_deveco_core::DeviceState::Online,
                },
            ],
        });
        crate::projects::mount_test_panel(
            window_id,
            "toolbar-workspace",
            std::path::PathBuf::from("toolbar-demo"),
            services,
            appearance,
            || {
                use open_deveco_core::{RunConfiguration, RunConfigurations};
                crate::i18n::init_i18n(LanguageOption::En);
                crate::plugins::initialize();
                crate::workbench::apply_keymap(Default::default());
                crate::workbench::bind(false);
                store::seed_plugin_editor_arkts("const alpha = 1;\n");
                let root = std::path::PathBuf::from("toolbar-demo");
                profiles::seed_profiles_for_test(
                    arkui_x_test_project(&root),
                    RunConfigurations {
                        items: vec![
                            RunConfiguration {
                                name: "HarmonyApp".into(),
                                module_name: "entry".into(),
                                target: BuildTarget::Hap,
                                ..Default::default()
                            },
                            RunConfiguration {
                                name: "SecondaryApp".into(),
                                module_name: "entry".into(),
                                target: BuildTarget::Hap,
                                ..Default::default()
                            },
                        ],
                        active: 0,
                    },
                );
                store::set_ui_language(LanguageOption::En);
                store::toggle_bottom_panel();
                store::refresh_devices();
                let probe = |key: &'static str, value: fn() -> String| {
                    text(move || format!("{key}={}", value()))
                };
                view()
                    .relative()
                    .size_full()
                    .flex_col()
                    .child(crate::theme::display::attach())
                    .child(
                        view()
                            .flex_1()
                            .w_full()
                            .min_h(px(0.))
                            .child(workspace_shell()),
                    )
                    .child(
                        view()
                            .w_full()
                            .flex_shrink_0()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_0p5()
                            .child(probe("tb-visible", || store::toolbar_visible().to_string()))
                            .child(probe("tb-pref", || store::toolbar_preference().to_string()))
                            .child(probe("tb-enabled", || {
                                (crate::workbench::action("menu.toolbar").enabled)().to_string()
                            }))
                            .child(probe("df-mode", || store::distraction_free().to_string()))
                            .child(probe("sb-visible", || {
                                store::status_bar_visible().to_string()
                            }))
                            .child(probe("pm-mode", || {
                                store::presentation_mode_active().to_string()
                            }))
                            .child(probe("cfg-active", || {
                                store::selected_module_label().to_string()
                            }))
                            .child(probe("dev-active", || {
                                store::selected_device_id().unwrap_or_default()
                            })),
                    )
                    .child(crate::plugins::plugin_window())
            },
        )
    }

    #[test]
    fn toolbar_appearance_toggle_preserves_state_and_restores_across_non_mac_and_mac_platforms()
    -> Result<(), String> {
        let timeout = Duration::from_secs(2);
        // 1. Non-macOS (Linux) across Light & Dark themes: system menu remains accessible
        //    both in expanded desktop bar and narrow hamburger fallback when Toolbar is hidden.
        for (idx, appearance) in [crate::Appearance::Light, crate::Appearance::Dark]
            .into_iter()
            .enumerate()
        {
            let shared = SharedStatusBarPrefs::default();
            *TOOLBAR_CTX.lock().unwrap() = Some((4040 + idx as u64, appearance, shared.clone()));
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<ToolbarWorkspaceHarness>());
            config.environment.os = Os::Linux;
            config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            config.viewport = Size::new(px(1400.), px(900.));
            let mut app = Headless::start(config).expect("toolbar linux workspace");

            app.wait_for("id:workspace-toolbar")?;
            app.wait_for("id:workspace-left")?;
            app.wait_for("id:workspace-dock")?;
            app.wait_for("id:workspace-footer")?;
            app.wait_for("tb-visible=true")?;
            app.wait_for("dev-active=dev-1")?;
            app.wait_for("id:toolbar.run_config >> HarmonyApp")?;

            // Select non-default run configuration and device before hiding Toolbar.
            app.press("id:toolbar.run_config")?;
            app.press("SecondaryApp")?;
            app.wait_for("cfg-active=SecondaryApp")?;
            app.wait_for("id:toolbar.run_config >> SecondaryApp")?;
            app.press("id:toolbar.device")?;
            app.wait_for("text:/NovaPhone/")?;
            app.press("text:/NovaPhone/")?;
            app.wait_for("dev-active=dev-2")?;

            let left_before = app.screen().layout("id:workspace-left")?.unwrap().bounds;
            let dock_before = app.screen().layout("id:workspace-dock")?.unwrap().bounds;
            let footer_before = app.screen().layout("id:workspace-footer")?.unwrap().bounds;

            // Hide Toolbar via Main Menu -> View -> Appearance -> Toolbar.
            presentation_menu(&mut app, "Toolbar")?;
            app.wait_for_gone("id:workspace-toolbar", timeout)?;
            app.wait_for_gone("id:toolbar.run_config", timeout)?;
            app.wait_for_gone("id:toolbar.device", timeout)?;
            app.wait_for_gone("id:toolbar.run", timeout)?;
            app.wait_for("id:workspace-titlebar")?;
            app.wait_for("tb-visible=false")?;
            app.wait_for("tb-pref=false")?;
            app.wait_for("df-mode=false")?;
            app.wait_for("sb-visible=true")?;
            app.wait_for("cfg-active=SecondaryApp")?;
            app.wait_for("dev-active=dev-2")?;
            assert_eq!(shared.inner.lock().unwrap().saved_toolbar, vec![false]);

            // Sidebars, bottom dock, and status bar remain mounted and undisturbed.
            assert_eq!(
                app.screen()
                    .layout("id:workspace-left")?
                    .unwrap()
                    .bounds
                    .size
                    .width,
                left_before.size.width
            );
            let dock_after = app.screen().layout("id:workspace-dock")?.unwrap().bounds;
            assert!(
                dock_after.size.height >= dock_before.size.height
                    && dock_after.size.height <= dock_before.size.height + px(6.),
                "expected dock height {} within [{}..={}]",
                dock_after.size.height.0,
                dock_before.size.height.0,
                (dock_before.size.height + px(6.)).0,
            );
            assert_eq!(
                app.screen()
                    .layout("id:workspace-footer")?
                    .unwrap()
                    .bounds
                    .size
                    .height,
                footer_before.size.height
            );

            // Wide non-macOS header exposes the expanded View menu directly while Toolbar is hidden;
            // Escape inside Action Palette cancels cleanly without changing Toolbar visibility.
            app.wait_for("View")?;
            app.press("Help")?;
            app.press("Find Action…")?;
            app.wait_for("id:workbench.query")?;
            app.type_text("id:workbench.query", "Toolbar")?;
            app.wait_for("id:workbench.result-0 >> Toolbar")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:workbench.query", timeout)?;
            app.wait_for("tb-visible=false")?;
            assert!(app.screen().layout("id:workspace-toolbar")?.is_none());

            // Narrow non-macOS viewport collapses cleanly to Main Menu button while Toolbar stays
            // hidden, allowing mouse recovery via Main Menu -> View -> Appearance -> Toolbar.
            app.set_viewport(Size::new(px(490.), px(900.)))?;
            app.wait_for("Main Menu")?;
            presentation_menu(&mut app, "Toolbar")?;
            app.wait_for("id:workspace-toolbar")?;
            app.wait_for("tb-visible=true")?;
            app.wait_for("tb-pref=true")?;
            app.set_viewport(Size::new(px(1400.), px(900.)))?;
            app.wait_for("id:toolbar.run_config >> SecondaryApp")?;
            app.wait_for("id:toolbar.device >> text:/NovaPhone/")?;
            assert_eq!(
                shared.inner.lock().unwrap().saved_toolbar,
                vec![false, true]
            );

            // Keyboard palette toggle OFF, enter & exit Presentation Mode: user's hidden Toolbar
            // preference survives Presentation Mode exit.
            app.press("Main Menu")?;
            app.press("Help")?;
            app.press("Find Action…")?;
            app.wait_for("id:workbench.query")?;
            app.type_text("id:workbench.query", "Toolbar")?;
            app.wait_for("id:workbench.result-0 >> Toolbar")?;
            app.press_key("enter")?;
            app.wait_for_gone("id:workbench.query", timeout)?;
            app.wait_for_gone("id:workspace-toolbar", timeout)?;
            app.wait_for("tb-visible=false")?;
            app.wait_for("tb-pref=false")?;

            app.press_key("ctrl+alt+shift+p")?;
            app.wait_for("pm-mode=true")?;
            app.wait_for("tb-enabled=false")?;
            app.press_key("escape")?;
            app.wait_for("pm-mode=false")?;
            app.wait_for("tb-enabled=true")?;
            app.wait_for("tb-pref=false")?;
            app.wait_for("tb-visible=false")?;
            assert!(app.screen().layout("id:workspace-toolbar")?.is_none());

            // Recover via wide View -> Appearance -> Toolbar directly.
            app.press("View")?;
            app.press("Appearance")?;
            app.press("Toolbar")?;
            app.wait_for("id:workspace-toolbar")?;
            app.wait_for("id:toolbar.run_config >> SecondaryApp")?;
            app.wait_for("id:toolbar.device >> text:/NovaPhone/")?;
        }

        // 2. macOS compact title bar preserves traffic-light safe insets without overlapping editor.
        let mac_prefs = SharedStatusBarPrefs::default();
        *TOOLBAR_CTX.lock().unwrap() = Some((4048, crate::Appearance::Dark, mac_prefs.clone()));
        let mut mac_cfg =
            EngineConfig::new(nsh_testing::windowed_root::<ToolbarWorkspaceHarness>());
        mac_cfg.environment.os = Os::MacOs;
        mac_cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        mac_cfg.viewport = Size::new(px(1200.), px(800.));
        let mut mac_app = Headless::start(mac_cfg).expect("toolbar mac workspace");
        mac_app.wait_for("id:workspace-toolbar")?;
        mac_app.wait_for("id:toolbar.run_config >> HarmonyApp")?;
        {
            use nsh_core::{
                Command, EventKind, EventPayload,
                desktop::{DesktopCommand, WindowEvent},
            };
            let window = mac_app
                .screen()
                .commands()
                .iter()
                .find_map(|(id, cmd)| match cmd {
                    Command::Desktop(cmd) if matches!(**cmd, DesktopCommand::OpenWindow(_)) => {
                        Some(*id)
                    }
                    _ => None,
                })
                .expect("desktop window");
            let controls = EdgeInsets {
                top: px(38.),
                left: px(82.),
                right: px(0.),
                bottom: px(0.),
            };
            mac_app.engine().control().dispatch_event(
                window,
                EventKind::Window,
                EventPayload::Window(Box::new(WindowEvent::TitleBar(controls))),
            );
            mac_app.set_environment("mac traffic lights", |e| {
                e.safe_area = EdgeInsets::default();
                e.title_bar = controls;
            })?;
        }

        mac_app.press_key("cmd+shift+p")?;
        mac_app.wait_for("id:workbench.query")?;
        mac_app.type_text("id:workbench.query", "Toolbar")?;
        mac_app.wait_for("id:workbench.result-0 >> Toolbar")?;
        mac_app.press_key("enter")?;
        mac_app.wait_for_gone("id:workbench.query", timeout)?;
        mac_app.wait_for_gone("id:workspace-toolbar", timeout)?;
        mac_app.wait_for("id:workspace-titlebar")?;
        mac_app.wait_for("tb-visible=false")?;

        let titlebar = mac_app
            .screen()
            .layout("id:workspace-titlebar")?
            .unwrap()
            .bounds;
        let editor = mac_app
            .screen()
            .layout("id:workspace-editor")?
            .unwrap()
            .bounds;
        assert_eq!(titlebar.origin.y, px(0.));
        assert_eq!(titlebar.origin.x, px(82.));
        assert!(
            titlebar.size.height >= px(37.),
            "expected macOS titlebar content height {} >= 37",
            titlebar.size.height.0
        );
        assert!(editor.origin.y >= px(38.));
        assert!(
            editor.origin.y >= titlebar.origin.y + titlebar.size.height,
            "editor {} overlapped macOS titlebar {}",
            editor.origin.y.0,
            (titlebar.origin.y + titlebar.size.height).0
        );
        mac_app.wait_for("id:workspace-left")?;
        mac_app.wait_for("id:workspace-footer")?;

        mac_app.press_key("cmd+shift+p")?;
        mac_app.wait_for("id:workbench.query")?;
        mac_app.type_text("id:workbench.query", "Toolbar")?;
        mac_app.wait_for("id:workbench.result-0 >> Toolbar")?;
        mac_app.press_key("enter")?;
        mac_app.wait_for_gone("id:workbench.query", timeout)?;
        mac_app.wait_for("id:workspace-toolbar")?;
        assert_eq!(
            mac_prefs.inner.lock().unwrap().saved_toolbar,
            vec![false, true]
        );

        // 3. Reopening with persisted `toolbar: false` starts with main toolbar hidden.
        let persisted = SharedStatusBarPrefs::default();
        persisted.inner.lock().unwrap().initial.toolbar = false;
        *TOOLBAR_CTX.lock().unwrap() = Some((4049, crate::Appearance::Light, persisted.clone()));
        let mut persist_cfg =
            EngineConfig::new(nsh_testing::windowed_root::<ToolbarWorkspaceHarness>());
        persist_cfg.environment.os = Os::Linux;
        persist_cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        persist_cfg.viewport = Size::new(px(1400.), px(900.));
        let mut persist_app = Headless::start(persist_cfg).expect("persisted hidden toolbar");
        persist_app.wait_for("id:workspace-titlebar")?;
        persist_app.wait_for("id:workspace-left")?;
        persist_app.wait_for("id:workspace-footer")?;
        persist_app.wait_for("tb-pref=false")?;
        persist_app.wait_for("tb-visible=false")?;
        assert!(
            persist_app
                .screen()
                .layout("id:workspace-toolbar")?
                .is_none()
        );

        persist_app.press("View")?;
        persist_app.press("Appearance")?;
        persist_app.press("Toolbar")?;
        persist_app.wait_for("id:workspace-toolbar")?;
        persist_app.wait_for("tb-visible=true")?;
        assert_eq!(persisted.inner.lock().unwrap().saved_toolbar, vec![true]);
        Ok(())
    }

    static COMPACT_CTX: std::sync::Mutex<Option<(u64, crate::Appearance, SharedStatusBarPrefs)>> =
        std::sync::Mutex::new(None);

    #[component]
    fn CompactModeWorkspaceHarness() -> impl IntoElement {
        let (window_id, appearance, prefs) = COMPACT_CTX.lock().unwrap().clone().unwrap();
        let mut services = crate::services::test_services();
        services.project = std::sync::Arc::new(StatusBarPrefProject {
            base: services.project.clone(),
            prefs,
        });
        crate::projects::mount_test_panel(
            window_id,
            "compact-workspace",
            std::path::PathBuf::from(format!("/samples/Atlas-{window_id}")),
            services,
            appearance,
            || {
                crate::i18n::init_i18n(LanguageOption::En);
                crate::plugins::initialize();
                crate::workbench::apply_keymap(Default::default());
                crate::workbench::bind(false);
                store::seed_sample_workspace_tree();
                crate::editor::compare::reset_workspace();
                crate::editor::compare::compare_value_with_clipboard(
                    "A".into(),
                    "const a = 2;\n".into(),
                );
                crate::editor::compare::source(false);
                store::set_ui_language(LanguageOption::En);
                store::toggle_bottom_panel();
                store::select_right_stripe_tab(RightPanelTab::Notifications);
                let probe = |key: &'static str, value: fn() -> String| {
                    text(move || format!("{key}={}", value()))
                };
                view()
                    .relative()
                    .size_full()
                    .flex_col()
                    .child(crate::theme::display::attach())
                    .child(
                        view()
                            .flex_1()
                            .w_full()
                            .min_h(px(0.))
                            .child(workspace_shell()),
                    )
                    .child(
                        view()
                            .w_full()
                            .flex_shrink_0()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_0p5()
                            .child(probe("cm-pref", || store::compact_mode().to_string()))
                            .child(probe("saved-cm", || {
                                store::preferences().compact_mode.to_string()
                            }))
                            .child(probe("ui-font", || {
                                store::preferences().interface.font_size.to_string()
                            }))
                            .child(probe("zoom", || crate::theme::display::zoom().to_string()))
                            .child(probe("ed-font", || {
                                format!("{:.1}", store::pane_editor_font_size(store::GroupId(0)))
                            }))
                            .child(probe("df-mode", || store::distraction_free().to_string()))
                            .child(probe("pm-mode", || {
                                store::presentation_mode_active().to_string()
                            }))
                            .child(probe("zm-mode", || store::zen_mode_active().to_string()))
                            .child(probe("tab-id", || {
                                format!(
                                    "editor-tab-{}",
                                    store::active_file_index().unwrap_or_default()
                                )
                            }))
                            .child(
                                crate::controls::secondary_button("Font18", || {
                                    store::quick_preference(|p| p.interface.font_size = 18);
                                })
                                .test_id("cm.bump_font"),
                            )
                            .child(
                                crate::controls::secondary_button("Font14", || {
                                    store::quick_preference(|p| p.interface.font_size = 14);
                                })
                                .test_id("cm.reset_font"),
                            ),
                    )
                    .child(crate::plugins::plugin_window())
            },
        )
    }

    #[test]
    fn compact_mode_tightens_workspace_chrome_preserves_typography_and_persists()
    -> Result<(), String> {
        let timeout = Duration::from_secs(2);
        for (idx, appearance) in [crate::Appearance::Light, crate::Appearance::Dark]
            .into_iter()
            .enumerate()
        {
            let shared = SharedStatusBarPrefs::default();
            *COMPACT_CTX.lock().unwrap() = Some((4080 + idx as u64, appearance, shared.clone()));
            let mut config =
                EngineConfig::new(nsh_testing::windowed_root::<CompactModeWorkspaceHarness>());
            config.environment.os = Os::Linux;
            config.environment.idiom = nsh_core::platform::Idiom::Desktop;
            config.viewport = Size::new(px(1500.), px(900.));
            let mut app = Headless::start(config).expect("compact workspace");

            app.wait_for("id:workspace-toolbar")?;
            app.wait_for("id:workspace-left")?;
            app.wait_for("id:workspace-dock")?;
            app.wait_for("id:workspace-footer")?;
            app.wait_for("id:workspace-path")?;
            app.wait_for("id:editor-tabs")?;
            app.wait_for("id:explorer.view")?;
            app.wait_for("id:tool-header")?;
            app.wait_for("id:project-node:entry")?;
            app.wait_for("cm-pref=false")?;
            app.wait_for("ui-font=14")?;
            app.wait_for("zoom=100")?;
            app.wait_for("ed-font=14.0")?;

            let active_tab_id = (0..8)
                .map(|i| format!("id:editor-tab-{i}"))
                .find(|sel| matches!(app.screen().layout(sel), Ok(Some(_))))
                .ok_or_else(|| "missing active editor tab".to_string())?;
            let compare_tab_id = (1..=32)
                .map(|i| format!("id:compare-tab-{i}"))
                .find(|sel| matches!(app.screen().layout(sel), Ok(Some(_))))
                .ok_or_else(|| "missing compare tab".to_string())?;
            app.wait_for("id:notices.tool-header")?;

            let measure = |app: &Headless, sel: &str| -> Result<Bounds<Points>, String> {
                let layout = app
                    .screen()
                    .layout(sel)?
                    .ok_or_else(|| format!("missing {sel}"))?;
                assert!(!layout.clipped, "{sel} clipped in {appearance:?}");
                Ok(layout.bounds)
            };

            // Standard density baseline measurements across all 6 surfaces.
            let std_left = measure(&app, "id:workspace-left")?;
            let std_stripe_l = measure(&app, "id:stripe.left")?;
            let std_stripe_r = measure(&app, "id:stripe.right")?;
            let std_term = measure(&app, "id:stripe.tool.tabs.terminal")?;
            let std_prob = measure(&app, "id:stripe.tool.tabs.problems")?;
            let std_tabs = measure(&app, "id:editor-tabs")?;
            let std_tab = measure(&app, &active_tab_id)?;
            let std_cmp_tab = measure(&app, &compare_tab_id)?;
            let std_explorer = measure(&app, "id:explorer.view")?;
            let std_dock_hdr = measure(&app, "id:tool-header")?;
            let std_notices_hdr = measure(&app, "id:notices.tool-header")?;
            let std_crumbs = measure(&app, "id:workspace-path")?;
            let std_footer = measure(&app, "id:workspace-footer")?;
            let std_pos = measure(&app, "id:status-position")?;
            let std_row = measure(&app, "id:project-node:entry")?;

            assert_eq!(std_left.origin.y, px(40.));
            assert_eq!(std_stripe_l.size.width, px(40.));
            assert_eq!(std_stripe_r.size.width, px(40.));
            assert_eq!(std_prob.origin.y - std_term.origin.y, px(40.));
            assert_eq!(std_tabs.size.height, px(40.));
            assert_eq!(std_tab.size.height, px(39.));
            assert_eq!(std_cmp_tab.size.height, px(37.));
            assert_eq!(std_explorer.size.height, px(28.));
            assert_eq!(std_dock_hdr.size.height, px(40.));
            assert_eq!(std_notices_hdr.size.height, px(40.));
            assert_eq!(std_crumbs.size.height, px(27.));
            assert_eq!(std_footer.size.height, px(32.));
            assert_eq!(std_pos.size.height, px(24.));
            assert_eq!(std_row.size.height, px(20.));

            // Escape inside View -> Appearance cancels cleanly without toggling.
            app.wait_for("Main Menu")?;
            app.press("Main Menu")?;
            app.press("View")?;
            app.press("Appearance")?;
            app.wait_for("Compact Mode")?;
            app.press_key("escape")?;
            app.wait_for_gone("Compact Mode", timeout)?;
            app.press_key("escape")?;
            app.press_key("escape")?;
            app.wait_for_gone("View", timeout)?;
            app.wait_for("cm-pref=false")?;

            // Enable Compact Mode via View -> Appearance -> Compact Mode.
            presentation_menu(&mut app, "Compact Mode")?;
            app.wait_for("cm-pref=true")?;
            app.wait_for("saved-cm=true")?;
            app.wait_for("df-mode=false")?;
            app.wait_for("pm-mode=false")?;
            app.wait_for("zm-mode=false")?;
            app.wait_for("ui-font=14")?;
            app.wait_for("zoom=100")?;
            app.wait_for("ed-font=14.0")?;

            let cmp_left = measure(&app, "id:workspace-left")?;
            let cmp_stripe_l = measure(&app, "id:stripe.left")?;
            let cmp_stripe_r = measure(&app, "id:stripe.right")?;
            let cmp_term = measure(&app, "id:stripe.tool.tabs.terminal")?;
            let cmp_prob = measure(&app, "id:stripe.tool.tabs.problems")?;
            let cmp_tabs = measure(&app, "id:editor-tabs")?;
            let cmp_tab = measure(&app, &active_tab_id)?;
            let cmp_cmp_tab = measure(&app, &compare_tab_id)?;
            let cmp_explorer = measure(&app, "id:explorer.view")?;
            let cmp_dock_hdr = measure(&app, "id:tool-header")?;
            let cmp_notices_hdr = measure(&app, "id:notices.tool-header")?;
            let cmp_crumbs = measure(&app, "id:workspace-path")?;
            let cmp_footer = measure(&app, "id:workspace-footer")?;
            let cmp_pos = measure(&app, "id:status-position")?;
            let cmp_row = measure(&app, "id:project-node:entry")?;

            assert_eq!(cmp_left.origin.y, px(34.));
            assert_eq!(cmp_stripe_l.size.width, px(32.));
            assert_eq!(cmp_stripe_r.size.width, px(32.));
            assert_eq!(cmp_prob.origin.y - cmp_term.origin.y, px(32.));
            assert_eq!(cmp_tabs.size.height, px(32.));
            assert_eq!(cmp_tab.size.height, px(31.));
            assert_eq!(cmp_cmp_tab.size.height, px(29.));
            assert!(
                cmp_tab.size.width < std_tab.size.width,
                "expected tighter compact tab width {} < {}",
                cmp_tab.size.width.0,
                std_tab.size.width.0
            );
            assert_eq!(cmp_explorer.size.height, px(24.));
            assert_eq!(cmp_dock_hdr.size.height, px(32.));
            assert_eq!(cmp_notices_hdr.size.height, px(32.));
            assert_eq!(cmp_crumbs.size.height, px(22.));
            assert_eq!(cmp_footer.size.height, px(26.));
            assert_eq!(cmp_pos.size.height, px(20.));
            assert_eq!(cmp_row.size.height, px(18.));

            // Popover & tree selection remain aligned and interactive in Compact Mode.
            app.press("id:stripe.more")?;
            app.wait_for("id:stripe.row.tabs.search")?;
            let search_row = measure(&app, "id:stripe.row.tabs.search")?;
            assert_eq!(search_row.size.height, px(20.));
            app.press_key("escape")?;
            app.wait_for_gone("id:stripe.row.tabs.search", timeout)?;

            // Increasing UI font size above 14pt keeps compact chrome text unclipped.
            app.press("id:cm.bump_font")?;
            app.wait_for("ui-font=18")?;
            assert!(measure(&app, "id:project-node:entry")?.size.height > px(18.));
            assert!(measure(&app, &active_tab_id)?.size.height > px(32.));
            assert!(measure(&app, &compare_tab_id)?.size.height > px(30.));
            assert!(measure(&app, "id:notices.tool-header")?.size.height > px(32.));
            assert!(measure(&app, "id:workspace-path")?.size.height > px(22.));
            assert!(measure(&app, "id:workspace-footer")?.size.height > px(26.));
            app.press("id:cm.reset_font")?;
            app.wait_for("ui-font=14")?;

            // Find Action Escape preserves Compact Mode; Enter toggles back to Standard Mode.
            app.press("Main Menu")?;
            app.press("Help")?;
            app.press("Find Action…")?;
            app.wait_for("id:workbench.query")?;
            app.type_text("id:workbench.query", "Compact Mode")?;
            app.wait_for("id:workbench.result-0 >> Toggle Compact Mode")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:workbench.query", timeout)?;
            app.wait_for("cm-pref=true")?;

            app.press("Main Menu")?;
            app.press("Help")?;
            app.press("Find Action…")?;
            app.wait_for("id:workbench.query")?;
            app.type_text("id:workbench.query", "Compact Mode")?;
            app.wait_for("id:workbench.result-0 >> Toggle Compact Mode")?;
            app.press_key("enter")?;
            app.wait_for_gone("id:workbench.query", timeout)?;
            app.wait_for("cm-pref=false")?;
            app.wait_for("saved-cm=false")?;
            assert_eq!(measure(&app, "id:workspace-left")?.origin.y, px(40.));
            assert_eq!(measure(&app, "id:stripe.left")?.size.width, px(40.));
            assert_eq!(measure(&app, "id:editor-tabs")?.size.height, px(40.));
            assert_eq!(measure(&app, &compare_tab_id)?.size.height, px(37.));
            assert_eq!(
                measure(&app, "id:notices.tool-header")?.size.height,
                px(40.)
            );
            assert_eq!(measure(&app, "id:workspace-footer")?.size.height, px(32.));
            assert_eq!(measure(&app, "id:project-node:entry")?.size.height, px(20.));
            assert_eq!(
                shared.inner.lock().unwrap().saved_compact,
                vec![true, true, true, false]
            );
        }

        // Persisted `compact_mode: true` restores immediately and stays active across project switches.
        let persisted = SharedStatusBarPrefs::default();
        persisted.inner.lock().unwrap().initial.compact_mode = true;
        for (proj_id, ap) in [
            (4088, crate::Appearance::Dark),
            (4089, crate::Appearance::Light),
        ] {
            *COMPACT_CTX.lock().unwrap() = Some((proj_id, ap, persisted.clone()));
            let mut persist_cfg =
                EngineConfig::new(nsh_testing::windowed_root::<CompactModeWorkspaceHarness>());
            persist_cfg.environment.os = Os::Linux;
            persist_cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
            persist_cfg.viewport = Size::new(px(1400.), px(900.));
            let mut persist_app =
                Headless::start(persist_cfg).expect("persisted compact workspace");
            persist_app.wait_for("cm-pref=true")?;
            persist_app.wait_for("saved-cm=true")?;
            persist_app.wait_for("id:workspace-left")?;
            persist_app.wait_for("id:workspace-footer")?;
            assert_eq!(
                persist_app
                    .screen()
                    .layout("id:workspace-left")?
                    .unwrap()
                    .bounds
                    .origin
                    .y,
                px(34.)
            );
            assert_eq!(
                persist_app
                    .screen()
                    .layout("id:stripe.left")?
                    .unwrap()
                    .bounds
                    .size
                    .width,
                px(32.)
            );
            assert_eq!(
                persist_app
                    .screen()
                    .layout("id:editor-tabs")?
                    .unwrap()
                    .bounds
                    .size
                    .height,
                px(32.)
            );
            assert_eq!(
                persist_app
                    .screen()
                    .layout("id:workspace-footer")?
                    .unwrap()
                    .bounds
                    .size
                    .height,
                px(26.)
            );
        }
        Ok(())
    }

    mod debug_dispatch_tests {
        use super::*;
        use open_deveco_core::{
            AppServices, BuildArtifact, BuildService, CoreResult, DeviceInfo, DeviceService,
            ProjectInfo, RunConfiguration, RunConfigurationKind, RunConfigurations, TestEvent,
            TestKind, TestRunReport, TestRunRequest, TestService, TestSuite,
        };
        use std::{
            path::Path,
            sync::{
                Arc, Mutex,
                atomic::{AtomicBool, AtomicUsize},
            },
        };

        #[derive(Clone, Default)]
        struct Events(Arc<Mutex<Vec<String>>>);

        impl Events {
            fn push(&self, line: impl Into<String>) {
                self.0.lock().unwrap().push(line.into());
            }
            fn snapshot(&self) -> Vec<String> {
                self.0.lock().unwrap().clone()
            }
        }

        struct BuildDouble {
            events: Events,
        }

        impl BuildService for BuildDouble {
            fn name(&self) -> &'static str {
                "debug-build-double"
            }
            fn sync_project(&self, _: &Path) -> CoreResult<()> {
                Ok(())
            }
            fn build(&self, _: &Path, target: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
                self.events.push("build");
                Ok(BuildArtifact {
                    target,
                    output_path: std::path::PathBuf::from("demo/entry-signed.hap"),
                    signed: true,
                })
            }
        }

        struct TestDouble {
            events: Events,
        }

        impl TestService for TestDouble {
            fn name(&self) -> &'static str {
                "debug-test-double"
            }
            fn discover(&self, _: &ProjectInfo) -> CoreResult<Vec<TestSuite>> {
                Ok(Vec::new())
            }
            fn run(
                &self,
                req: &TestRunRequest,
                _: &AtomicBool,
                _: &mut dyn FnMut(TestEvent),
            ) -> CoreResult<TestRunReport> {
                let group = req
                    .group
                    .as_ref()
                    .map(|(module, kind)| format!("{module}:{kind:?}"))
                    .unwrap_or_else(|| "all".into());
                self.events.push(format!(
                    "test:debug={}:group={group}:targets={}",
                    req.debug.is_some(),
                    req.targets.len()
                ));
                Ok(TestRunReport::default())
            }
        }

        struct DeviceDouble {
            events: Events,
        }

        impl DeviceService for DeviceDouble {
            fn name(&self) -> &'static str {
                "debug-device-double"
            }
            fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
                Ok(Vec::new())
            }
            fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
                self.events.push("device-install");
                Ok(())
            }
        }

        struct Doubles {
            events: Events,
            build: Arc<BuildDouble>,
            tests: Arc<TestDouble>,
            device: Arc<DeviceDouble>,
            saves: Arc<AtomicUsize>,
        }

        impl Doubles {
            fn new() -> Self {
                let events = Events::default();
                Self {
                    events: events.clone(),
                    build: Arc::new(BuildDouble {
                        events: events.clone(),
                    }),
                    tests: Arc::new(TestDouble {
                        events: events.clone(),
                    }),
                    device: Arc::new(DeviceDouble { events }),
                    saves: Arc::new(AtomicUsize::new(0)),
                }
            }

            fn install(&self) -> RestoreConfigServices {
                let previous = crate::services::default_services();
                let original = crate::services::test_services();
                crate::services::set_app_services(AppServices {
                    project: Arc::new(MockCrossConfigProject::new(Arc::clone(&self.saves))),
                    build: self.build.clone(),
                    tests: self.tests.clone(),
                    device: self.device.clone(),
                    ..original
                });
                RestoreConfigServices(previous)
            }
        }

        fn project(root: &Path) -> ProjectInfo {
            ProjectInfo {
                arkui_x: None,
                name: "dispatch-demo".into(),
                root: root.to_path_buf(),
                bundle_name: Some("com.example.demo".into()),
                modules: vec![open_deveco_core::ModuleInfo {
                    name: "entry".into(),
                    kind: open_deveco_core::ModuleKind::Entry,
                    root: root.join("entry"),
                    targets: vec![open_deveco_core::ModuleTargetInfo {
                        name: "default".into(),
                        apply_to_products: Vec::new(),
                    }],
                    abilities: vec!["EntryAbility".into()],
                    device_types: vec!["phone".into()],
                }],
                products: vec![open_deveco_core::ProductInfo {
                    name: "default".into(),
                    bundle_name: Some("com.example.demo".into()),
                    ..Default::default()
                }],
                build_modes: vec!["debug".into(), "release".into()],
            }
        }

        fn profile(name: &str, kind: RunConfigurationKind) -> RunConfiguration {
            RunConfiguration {
                name: name.into(),
                kind,
                product_name: "default".into(),
                module_name: "entry".into(),
                target_name: "default".into(),
                target: BuildTarget::Hap,
                ..Default::default()
            }
        }

        fn profiles() -> RunConfigurations {
            let mut hvigor = profile("Hvigor", RunConfigurationKind::HvigorTask);
            hvigor.hvigor_task = "assembleApp".into();
            let mut compound = profile("Compound", RunConfigurationKind::Compound);
            compound.compound_targets = vec!["App".into()];
            RunConfigurations {
                items: vec![
                    profile("App", RunConfigurationKind::App),
                    profile("Attach", RunConfigurationKind::Attach),
                    profile("Local", RunConfigurationKind::LocalTest),
                    profile("Ohos", RunConfigurationKind::OhosTest),
                    hvigor,
                    compound,
                ],
                active: 0,
            }
        }

        fn test_suite(kind: TestKind) -> TestSuite {
            TestSuite {
                module: "entry".into(),
                kind,
                file: std::path::PathBuf::from("entry/src/test/Math.test.ets"),
                name: "Math".into(),
                line: 1,
                parents: Vec::new(),
                skipped: false,
                cases: Vec::new(),
            }
        }

        fn seed_workspace(root: &Path) {
            crate::plugins::initialize();
            crate::store::seed_plugin_editor();
            crate::store::testing::tree().update(|tree| {
                tree.scanning = false;
                tree.suites = vec![
                    test_suite(TestKind::LocalTest),
                    test_suite(TestKind::OhosInstrumentTest),
                ];
            });
            profiles::seed_profiles_for_test(project(root), profiles());
        }

        fn has_text(screen: &nsh_testing::Screen, needle: &str) -> bool {
            screen.texts().iter().any(|text| text.contains(needle))
        }

        #[component]
        fn RowDebugHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            let root = std::env::temp_dir().join("open-deveco-test-row-debug-dispatch");
            seed_workspace(&root);
            let _pump = set_interval(Duration::from_millis(15), store::poll_runtime_streams);
            view()
                .size_full()
                .flex_col()
                .child(test_run_controls())
                .child(crate::windows::attach::window())
                .child(text(|| {
                    format!(
                        "active={} attach={} busy={} status={}",
                        profiles::active_name(),
                        crate::windows::attach::is_open(),
                        store::build_busy(),
                        store::status_message()
                    )
                }))
        }

        #[test]
        fn config_row_debug_dispatches_builtin_configuration_types_with_service_doubles()
        -> Result<(), String> {
            let doubles = Doubles::new();
            let _restore = doubles.install();
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<RowDebugHarness>());
            config.environment.os = Os::MacOs;
            config.viewport = Size::new(px(1280.), px(720.));
            let mut app = Headless::start(config).unwrap();

            app.wait_for("id:toolbar.run_config")?;
            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.debug-config.1")?;
            assert!(app.screen().enabled("id:toolbar.debug-config.1")?);
            app.press("id:toolbar.debug-config.1")?;
            app.wait_for("text:/attach=true/")?;
            app.press("id:attach.cancel")?;
            app.wait_for("text:/attach=false/")?;
            app.press_key("escape")?;

            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.debug-config.2")?;
            assert!(app.screen().enabled("id:toolbar.debug-config.2")?);
            app.press("id:toolbar.debug-config.2")?;
            app.wait_until("local test debug", Duration::from_secs(5), |screen| {
                doubles
                    .events
                    .snapshot()
                    .iter()
                    .any(|event| event == "test:debug=true:group=entry:LocalTest:targets=0")
                    && has_text(screen, "busy=false")
            })?;
            app.press_key("escape")?;

            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.debug-config.3")?;
            assert!(app.screen().enabled("id:toolbar.debug-config.3")?);
            app.press("id:toolbar.debug-config.3")?;
            app.wait_until("ohos test debug", Duration::from_secs(5), |screen| {
                doubles.events.snapshot().iter().any(|event| {
                    event == "test:debug=true:group=entry:OhosInstrumentTest:targets=0"
                }) && has_text(screen, "busy=false")
            })?;
            app.press_key("escape")?;

            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.debug-config.4")?;
            assert!(!app.screen().enabled("id:toolbar.debug-config.4")?);
            assert!(
                app.screen()
                    .press_target("id:toolbar.debug-config.4")?
                    .is_none()
            );
            assert_eq!(
                app.screen()
                    .accessibility(Some("id:toolbar.debug-config.4"))?
                    .unwrap()
                    .label
                    .as_deref(),
                Some("Debug — Hvigor task configurations cannot be debugged")
            );

            app.press_key("escape")?;
            app.press("id:toolbar.run_config")?;
            app.wait_for("id:toolbar.debug-config.5")?;
            assert!(!app.screen().enabled("id:toolbar.debug-config.5")?);
            assert_eq!(
                app.screen()
                    .accessibility(Some("id:toolbar.debug-config.5"))?
                    .unwrap()
                    .label
                    .as_deref(),
                Some("Debug — Compound configurations cannot be debugged")
            );

            assert_eq!(
                doubles.events.snapshot(),
                vec![
                    "test:debug=true:group=entry:LocalTest:targets=0".to_owned(),
                    "test:debug=true:group=entry:OhosInstrumentTest:targets=0".to_owned(),
                ]
            );
            Ok(())
        }

        #[component]
        fn MenuDebugHarness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            let root = std::env::temp_dir().join("open-deveco-test-menu-debug-dispatch");
            seed_workspace(&root);
            let _pump = set_interval(Duration::from_millis(15), store::poll_runtime_streams);
            view()
                .size_full()
                .flex_col()
                .child(crate::app_menu::expanded_menu())
                .child(crate::windows::attach::window())
                .child(crate::controls::secondary_button("Select Attach", || {
                    profiles::choose(1)
                }))
                .child(crate::controls::secondary_button("Select Local", || {
                    profiles::choose(2)
                }))
                .child(crate::controls::secondary_button("Select Ohos", || {
                    profiles::choose(3)
                }))
                .child(crate::controls::secondary_button("Select Hvigor", || {
                    profiles::choose(4)
                }))
                .child(crate::controls::secondary_button("Select Compound", || {
                    profiles::choose(5)
                }))
                .child(crate::controls::secondary_button("Direct Debug", || {
                    store::trigger_debug()
                }))
                .child(text(|| {
                    format!(
                        "active={} attach={} busy={} status={}",
                        profiles::active_name(),
                        crate::windows::attach::is_open(),
                        store::build_busy(),
                        store::status_message()
                    )
                }))
        }

        #[test]
        fn main_menu_debug_dispatches_builtin_configuration_types_with_service_doubles()
        -> Result<(), String> {
            let doubles = Doubles::new();
            let _restore = doubles.install();
            let mut config = EngineConfig::new(nsh_testing::windowed_root::<MenuDebugHarness>());
            config.environment.os = Os::Windows;
            config.viewport = Size::new(px(1280.), px(720.));
            let mut app = Headless::start(config).unwrap();
            let debug_label = |name: &str| format!("Debug ‘{name}’");

            app.wait_for("text:/active=App/")?;
            app.press("Select Attach")?;
            app.wait_for("text:/active=Attach/")?;
            app.press("Run")?;
            app.press(&debug_label("Attach"))?;
            app.wait_for("text:/attach=true/")?;
            app.press("id:attach.cancel")?;
            app.wait_for("text:/attach=false/")?;
            app.press_key("escape")?;

            app.press("Select Local")?;
            app.wait_for("text:/active=Local/")?;
            app.press("Run")?;
            app.press(&debug_label("Local"))?;
            app.wait_until("local test debug", Duration::from_secs(5), |screen| {
                doubles
                    .events
                    .snapshot()
                    .iter()
                    .any(|event| event == "test:debug=true:group=entry:LocalTest:targets=0")
                    && has_text(screen, "busy=false")
            })?;
            app.press_key("escape")?;

            app.press("Select Ohos")?;
            app.wait_for("text:/active=Ohos/")?;
            app.press("Run")?;
            app.press(&debug_label("Ohos"))?;
            app.wait_until("ohos test debug", Duration::from_secs(5), |screen| {
                doubles.events.snapshot().iter().any(|event| {
                    event == "test:debug=true:group=entry:OhosInstrumentTest:targets=0"
                }) && has_text(screen, "busy=false")
            })?;
            app.press_key("escape")?;

            app.press("Select Hvigor")?;
            app.wait_for("text:/active=Hvigor/")?;
            app.press("Run")?;
            app.wait_for("text:/Hvigor task configurations cannot be debugged/")?;
            assert!(!app.screen().enabled(&debug_label("Hvigor"))?);
            app.press_key("escape")?;
            app.press("Direct Debug")?;
            app.wait_for("text:/status=Hvigor task configurations cannot be debugged/")?;

            app.press("Select Compound")?;
            app.wait_for("text:/active=Compound/")?;
            app.press("Run")?;
            app.wait_for("text:/Compound configurations cannot be debugged/")?;
            assert!(!app.screen().enabled(&debug_label("Compound"))?);
            app.press_key("escape")?;
            app.press("Direct Debug")?;
            app.wait_for("text:/status=Compound configurations cannot be debugged/")?;

            assert_eq!(
                doubles.events.snapshot(),
                vec![
                    "test:debug=true:group=entry:LocalTest:targets=0".to_owned(),
                    "test:debug=true:group=entry:OhosInstrumentTest:targets=0".to_owned(),
                ]
            );
            Ok(())
        }
    }

    #[component]
    fn PowerSaveStatusHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::set_power_save_mode(false);
        view()
            .size_full()
            .flex_col()
            .child(
                crate::controls::secondary_button("Enable Power Save", || {
                    store::set_power_save_mode(true);
                })
                .test_id("power.enable"),
            )
            .child(view().w_full().child(status_bar()))
    }

    #[test]
    fn power_save_status_indicator_explains_scope_and_toggles_off() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PowerSaveStatusHarness>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut app = Headless::start(config).expect("power save status");
        app.wait_for("id:status-customize")?;
        assert!(!app.screen().matches("id:status-power-save")?);

        app.press("id:power.enable")?;
        app.wait_for("id:status-power-save")?;

        app.press("id:status-power-save")?;
        app.wait_for("id:status-power-save-toggle")?;
        app.wait_for("text:/automatic document analysis/")?;
        app.press("id:status-power-save-toggle")?;
        app.wait_for_gone("id:status-power-save-toggle", Duration::from_secs(1))?;
        app.wait_for_gone("id:status-power-save", Duration::from_secs(1))?;

        app.press("id:status-customize")?;
        app.wait_for("text:/Power Save Mode/")?;
        Ok(())
    }
}
