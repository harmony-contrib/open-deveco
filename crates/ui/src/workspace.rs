//! DevEco 风格工作区布局壳层：
//! 顶部将可折叠菜单、工程、Git 和运行配置集成到一行窗口标题栏；
//! 两侧工具条之间是三栏编辑区和共用的全宽停靠面板，底部保留全局状态栏。

use std::time::Duration;

use crate::store::configurations as profiles;
use nsh_base::{h_resizable, resizable_panel, theme, v_resizable};
use nsh_core::prelude::*;
use nsh_core::{EllipsizeMode, LineHeight};
use open_deveco_core::{BuildMode, BuildTarget, EmulatorCommand, EmulatorStatus, LogRecordLevel};

use crate::controls::{
    app_icon, badge_pill, command_menu_action, context_menu_action, context_submenu,
    floating_context_menu_layer, hint_tooltip, hint_tooltip_with_shortcut, icon_button,
    icon_menu_action, icon_menu_check_action, item_background, lucide_icon, menu_divider, popup,
    popup_menu, spinner_icon, stripe_button, tool_title, top_menu, with_context_menu,
};
use crate::editor::editor_pane;
use crate::i18n::{LanguageOption, tr};
use crate::icons::Lucide;
use crate::modals::{actions_popup, local_history_modal, symbol_field, workspace_symbol_modal};
use crate::panels::{
    debug_panel, hilog_panel, inspector_body, left_explorer_panel, logs_panel, previewer_body,
    problems_panel, profiler_panel, references_panel, terminal_panel,
};
use crate::store::{self, Activity, BottomTab, LeftToolTab, RightPanelTab};

pub(crate) fn find_in_files() {
    open_search(false);
}
pub(crate) fn replace_in_files() {
    open_search(true);
}
fn open_search(replace: bool) {
    crate::panels::search::open(replace);
    if !store::show_left_sidebar() || store::active_left_tab() != LeftToolTab::Search {
        store::select_left_stripe_tab(LeftToolTab::Search);
    }
}

/// 构建 DevEco Studio 工作区布局。
pub fn workspace_shell() -> impl IntoElement {
    store::git::watch();
    store::vision::watch(false);
    store::vision::watch(true);
    store::watch_inlay_hints(false);
    store::watch_inlay_hints(true);
    crate::plugins::bind_shortcuts();
    let shift = crate::projects::local::<crate::workbench::DoubleShift>();
    let _watch_poll = set_interval(Duration::from_millis(500), store::poll_workspace_fs_changes);
    let _stream_poll = set_interval(Duration::from_millis(120), store::poll_runtime_streams);

    view()
        .on_key_down(move |e: &nsh_core::KeyEvent| {
            if e.key.as_ref() == "Escape" && !e.is_composing {
                store::ai::dismiss_inline();
                store::clear_hover_tooltip();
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
        .child(work_area())
        .child(status_bar())
        .child(when(store::editing_symbol, symbol_field))
        .child(when(store::showing_actions, actions_popup))
        .child(when(store::cpp::visible, crate::modals::cpp::dialog))
        .child(when(
            store::show_workspace_symbol_modal,
            workspace_symbol_modal,
        ))
        .child(when(
            store::refactor::visible,
            crate::modals::refactor_dialog,
        ))
        .child(when(
            store::migration::settings_open,
            crate::panels::migration::settings,
        ))
        .child(when(
            store::source::visible,
            crate::panels::source::editor_popup,
        ))
        .child(when(
            || store::source::reference::form().with(|f| f.visible),
            crate::panels::source::doc_popup,
        ))
        .child(local_history_modal())
        .child(crate::editor::compare::compare_modal())
        .child(when(crate::plugins::vcs::workflows::visible, || {
            crate::modals::dismiss_on_escape(crate::plugins::vcs::workflows::close);
            dynamic(crate::plugins::vcs::workflows::dialog)
        }))
        .child(when(crate::plugins::vcs::merge::listing, || {
            dynamic(crate::plugins::vcs::merge::conflicts)
        }))
        .child(when(
            move || store::hover_tooltip().is_some(),
            hover_tooltip_popup,
        ))
        .child(floating_context_menu_layer())
}

pub(crate) fn hover_tooltip_popup() -> impl IntoElement {
    use nsh_base::text_view::{Image, Parser, TextView, TextViewImageContext};

    fn action(key: &'static str, on_press: fn()) -> impl IntoElement {
        nsh_base::button()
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
        .on_press_outside(|_: &Point<Points>| store::clear_hover_tooltip())
        .on_cancel(store::clear_hover_tooltip)
        .child(
            view()
                .test_id("editor-hover")
                .w(px(460.))
                .max_w(relative(1.))
                .flex_col()
                .rounded(move || theme().radius)
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .on_mouse_enter(|_: &MouseEvent| store::enter_hover_tooltip())
                .on_mouse_leave(|_: &MouseEvent| store::exit_hover_tooltip())
                .child(
                    scroll().w_full().max_h(px(270.)).min_h(px(0.)).child(
                        view().w_full().p_2p5().child(
                            nsh_base::text_view()
                                .component_ref(&body)
                                .markdown(|| store::hover_tooltip().map(|t| t.text))
                                .selectable(true)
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
                                    || store::hover_tooltip().is_some_and(|t| t.has_diagnostics),
                                    || action("modals.code_actions_title", store::hover_fix),
                                ))
                                .child(when(
                                    || store::hover_tooltip().is_some_and(|t| t.symbol.is_some()),
                                    || action("source.show_api", store::hover_reference),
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

fn editor_command(id: &'static str) -> AnyElement {
    let action = crate::workbench::action(id);
    command_menu_action(None, id, action.run)
        .disabled(move || !(action.enabled)())
        .into_element()
}

/// The two presentations share all commands, including plugin contributions.
fn menu_groups() -> Vec<(Lucide, &'static str, Vec<AnyElement>)> {
    vec![
        (
            Lucide::File,
            "menu.file",
            vec![
                context_submenu(Some(Lucide::FilePlus), tr("menu.new"), {
                    let mut entries = vec![
                        command_menu_action(
                            Some(Lucide::Plus),
                            "menu.new_project",
                            store::open_new_project_modal,
                        )
                        .into_element(),
                        command_menu_action(
                            Some(Lucide::GitBranch),
                            "welcome.clone_repo",
                            store::open_clone_repo_modal,
                        )
                        .into_element(),
                        menu_divider().into_element(),
                    ];
                    entries.extend(crate::windows::scaffold::menu(None));
                    entries.push(crate::windows::transfer::imports(None));
                    entries.extend([
                        menu_divider().into_element(),
                        command_menu_action(Some(Lucide::FilePlus), "explorer.new_file", || {
                            store::begin_new_entry(String::new(), false)
                        })
                        .into_element(),
                        command_menu_action(
                            Some(Lucide::FolderPlus),
                            "explorer.new_folder",
                            || store::begin_new_entry(String::new(), true),
                        )
                        .into_element(),
                    ]);
                    entries
                })
                .into_element(),
                command_menu_action(
                    Some(Lucide::FolderOpen),
                    "menu.open_project",
                    store::open_project_dialog,
                )
                .into_element(),
                crate::windows::transfer::entry(store::transfer::Mode::ExportModule, None),
                crate::windows::transfer::entry(store::transfer::Mode::ExportScope, None),
                crate::windows::transfer::entry(store::transfer::Mode::Pcid, None),
                crate::windows::transfer::entry(store::transfer::Mode::Migrate, None),
                command_menu_action(
                    Some(Lucide::FolderPlus),
                    "vcs.attach",
                    store::attach_folders,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::FileDown),
                    "menu.save_file",
                    store::save_active_file,
                )
                .into_element(),
                editor_command("editor.reopen_tab"),
                menu_divider().into_element(),
                command_menu_action(
                    Some(Lucide::CloudDownload),
                    "menu.sdk_manager",
                    store::open_sdk_settings,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::FolderCog),
                    "signing.structure",
                    crate::windows::signing::open_structure,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::Settings),
                    "menu.settings",
                    store::open_preferences,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::House),
                    "menu.back_welcome",
                    store::back_to_welcome,
                )
                .into_element(),
                crate::plugins::main_menu("menu.file"),
            ],
        ),
        (
            Lucide::Pencil,
            "menu.edit",
            vec![
                editor_command("editing.expand"),
                editor_command("editing.shrink"),
                editor_command("navigation.next_match"),
                menu_divider().into_element(),
                editor_command("editing.join"),
                editor_command("editing.duplicate"),
                editor_command("editing.duplicate_up"),
                editor_command("editing.delete"),
                menu_divider().into_element(),
                command_menu_action(Some(Lucide::Search), "lookup.find", || {
                    crate::editor::find::open(false)
                })
                .into_element(),
                command_menu_action(Some(Lucide::Replace), "lookup.replace", || {
                    crate::editor::find::open(true)
                })
                .into_element(),
                menu_divider().into_element(),
                command_menu_action(
                    Some(Lucide::SearchCode),
                    "menu.find_in_files",
                    find_in_files,
                )
                .into_element(),
                command_menu_action(Some(Lucide::ReplaceAll), "lookup.files", replace_in_files)
                    .into_element(),
            ],
        ),
        (
            Lucide::Eye,
            "menu.view",
            vec![
                command_menu_action(
                    Some(Lucide::PanelsLeftBottom),
                    "menu.toggle_explorer",
                    store::toggle_left_sidebar,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::Columns2),
                    "menu.toggle_right_panel",
                    store::toggle_right_panel,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::Rows2),
                    "menu.toggle_bottom_panel",
                    store::toggle_bottom_panel,
                )
                .into_element(),
                menu_divider().into_element(),
                {
                    let wrap = crate::workbench::action("editor.soft_wrap");
                    icon_menu_check_action(
                        || store::presentation_controls().wrapped,
                        tr(wrap.id),
                        wrap.run,
                    )
                    .disabled(move || !(wrap.enabled)())
                    .into_element()
                },
                editor_command("editor.increase_font_size"),
                editor_command("editor.decrease_font_size"),
                editor_command("editor.reset_font_size"),
                crate::plugins::main_menu("menu.view"),
            ],
        ),
        (
            Lucide::Waypoints,
            "menu.navigate",
            vec![
                command_menu_action(
                    Some(Lucide::ArrowLeft),
                    "navigation.back",
                    store::navigation::back,
                )
                .disabled(|| !store::navigation::can_back())
                .into_element(),
                command_menu_action(
                    Some(Lucide::ArrowRight),
                    "navigation.forward",
                    store::navigation::forward,
                )
                .disabled(|| !store::navigation::can_forward())
                .into_element(),
                command_menu_action(
                    Some(Lucide::LocateFixed),
                    "navigation.goto",
                    crate::editor::navigation::open,
                )
                .into_element(),
                editor_command("navigation.next_error"),
                editor_command("navigation.previous_error"),
                editor_command("explorer.locate_file"),
                command_menu_action(Some(Lucide::FileCode), "cpp.switch", store::cpp::switch)
                    .disabled(|| !store::cpp::is_cpp())
                    .into_element(),
                command_menu_action(Some(Lucide::ListTree), "cpp.import", store::cpp::hierarchy)
                    .disabled(|| !store::cpp::is_cpp())
                    .into_element(),
                command_menu_action(
                    Some(Lucide::FolderBookmark),
                    "navigation.mark",
                    store::navigation::toggle_bookmark,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::ChevronRight),
                    "navigation.next",
                    store::navigation::next_bookmark,
                )
                .disabled(|| !store::navigation::has_marks())
                .into_element(),
            ],
        ),
        (
            Lucide::CodeXml,
            "menu.code",
            vec![
                editor_command("editing.complete"),
                editor_command("editing.line_comment"),
                editor_command("editing.block_comment"),
                editor_command("editing.move_down"),
                editor_command("editing.move_up"),
                menu_divider().into_element(),
                crate::controls::context_submenu(
                    Some(Lucide::ShieldCheck),
                    tr("inspection.linter"),
                    [
                        command_menu_action(
                            Some(Lucide::ShieldCheck),
                            "inspection.full",
                            store::inspection::linter::full,
                        )
                        .into_element(),
                        command_menu_action(
                            Some(Lucide::GitCompare),
                            "inspection.incremental",
                            store::inspection::linter::incremental,
                        )
                        .disabled(|| !store::inspection::linter::git_available())
                        .into_element(),
                        command_menu_action(
                            Some(Lucide::FileCog),
                            "inspection.generate",
                            store::inspection::linter::generate,
                        )
                        .into_element(),
                        menu_divider().into_element(),
                        command_menu_action(
                            Some(Lucide::FileUp),
                            "inspection.import",
                            store::inspection::linter::import,
                        )
                        .into_element(),
                    ],
                )
                .into_element(),
                when(store::cpp::is_cpp, || {
                    context_submenu(
                        Some(Lucide::FileCode),
                        tr("cpp.generate"),
                        store::cpp::ACTIONS.map(|kind| {
                            icon_menu_action(
                                Some(Lucide::Sparkles),
                                tr(store::cpp::generate_key(kind)),
                                None,
                                move || store::cpp::generate(kind),
                            )
                            .into_element()
                        }),
                    )
                })
                .into_element(),
                when(store::cpp::cmake, || {
                    command_menu_action(Some(Lucide::FilePlus), "cpp.insert", store::cpp::insert)
                })
                .into_element(),
                command_menu_action(
                    Some(Lucide::ShieldCheck),
                    "menu.code_lint",
                    store::trigger_lint,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::SearchCode),
                    "inspection.inspect",
                    store::inspection::start,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::Lightbulb),
                    "inspection.fix",
                    store::inspection::fix_current,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::SlidersHorizontal),
                    "menu.code_format",
                    store::format_active_file,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::Sparkles),
                    "vision.optimize",
                    store::optimize_imports,
                )
                .into_element(),
                menu_divider().into_element(),
                command_menu_action(
                    Some(Lucide::SearchCode),
                    "menu.references",
                    store::find_references_at_cursor,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::Pencil),
                    "modals.rename_symbol_title",
                    store::begin_rename_symbol_at_cursor,
                )
                .into_element(),
                context_submenu(
                    Some(Lucide::Wrench),
                    tr("menu.refactor"),
                    crate::panels::source::actions(false),
                )
                .into_element(),
                context_submenu(
                    Some(Lucide::Sparkles),
                    tr("source.generate"),
                    crate::panels::source::actions(true),
                )
                .into_element(),
                context_submenu(
                    Some(Lucide::Waypoints),
                    tr("menu.navigate"),
                    crate::panels::source::navigation_actions(),
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::BookOpen),
                    "source.docs",
                    store::source::reference::open_export,
                )
                .into_element(),
                when(store::refactor::available, || {
                    command_menu_action(
                        Some(Lucide::SlidersHorizontal),
                        "refactor.open",
                        store::refactor::open,
                    )
                })
                .into_element(),
                when(store::can_undo_plugin_workspace_edit, || {
                    command_menu_action(Some(Lucide::Undo2), "plugin_tools.undo", || {
                        store::undo_plugin_workspace_edit();
                    })
                })
                .into_element(),
                when(store::can_redo_plugin_workspace_edit, || {
                    command_menu_action(Some(Lucide::RotateCw), "refactor.redo", || {
                        store::redo_plugin_workspace_edit();
                    })
                })
                .into_element(),
                command_menu_action(
                    Some(Lucide::Lightbulb),
                    "modals.code_actions_title",
                    store::request_code_actions_at_cursor,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::Search),
                    "workbench.everywhere",
                    crate::plugins::open_everywhere,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::Terminal),
                    "workbench.commands",
                    crate::plugins::open_palette,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::CodeXml),
                    "workbench.definition",
                    crate::workbench::definition,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::Laptop),
                    "workbench.lite_companion",
                    store::open_lite_companion,
                )
                .disabled(|| store::lite_companion().is_none())
                .into_element(),
                command_menu_action(
                    Some(Lucide::SearchCode),
                    "modals.workspace_symbol_title",
                    store::open_workspace_symbol_modal,
                )
                .into_element(),
                command_menu_action(Some(Lucide::FlaskConical), "testing.create_local", || {
                    store::testing::generate_current(open_deveco_core::TestKind::LocalTest, false)
                })
                .disabled(|| !store::testing::can_generate())
                .into_element(),
                command_menu_action(
                    Some(Lucide::FlaskConical),
                    "testing.create_instrument",
                    || {
                        store::testing::generate_current(
                            open_deveco_core::TestKind::OhosInstrumentTest,
                            false,
                        )
                    },
                )
                .disabled(|| !store::testing::can_generate())
                .into_element(),
                command_menu_action(Some(Lucide::FlaskConical), "testing.create_mock", || {
                    store::testing::generate_current(open_deveco_core::TestKind::LocalTest, true)
                })
                .disabled(|| !store::testing::can_generate())
                .into_element(),
                crate::plugins::main_menu("menu.code"),
            ],
        ),
        (
            Lucide::Hammer,
            "menu.build",
            [
                command_menu_action(
                    Some(Lucide::RefreshCw),
                    "menu.sync_project",
                    store::trigger_sync,
                )
                .disabled(store::build_busy)
                .into_element(),
                command_menu_action(
                    Some(Lucide::Hammer),
                    "menu.build_target",
                    store::trigger_build,
                )
                .disabled(store::build_busy)
                .into_element(),
                context_submenu(
                    Some(Lucide::Package),
                    tr("run_config.build_as"),
                    BuildTarget::ALL.map(|target| {
                        icon_menu_action(
                            Some(Lucide::Package),
                            target.as_str().to_uppercase(),
                            None,
                            move || store::build_as(target),
                        )
                        .disabled(store::build_busy)
                        .into_element()
                    }),
                )
                .into_element(),
                menu_divider().into_element(),
            ]
            .into_iter()
            .chain(build_packaging_and_analysis_items())
            .chain([
                menu_divider().into_element(),
                icon_menu_check_action(
                    || profiles::mode() == BuildMode::Debug,
                    tr("run_config.debug"),
                    || profiles::set_mode(BuildMode::Debug),
                )
                .into_element(),
                icon_menu_check_action(
                    || profiles::mode() == BuildMode::Release,
                    tr("run_config.release"),
                    || profiles::set_mode(BuildMode::Release),
                )
                .into_element(),
                icon_menu_action(
                    Some(Lucide::ShieldCheck),
                    profiles::sign_action,
                    None,
                    profiles::toggle_sign,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::SlidersHorizontal),
                    "run_config.edit",
                    profiles::open,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::OctagonX),
                    "panels.build_cancel",
                    store::cancel_active_build,
                )
                .disabled(|| !store::can_cancel())
                .into_element(),
                native_actions(),
                crate::plugins::main_menu("menu.build"),
            ])
            .collect(),
        ),
        (
            Lucide::Play,
            "menu.run",
            vec![
                icon_menu_action(
                    Some(Lucide::Play),
                    || store::run_action_label("toolbar.run"),
                    crate::workbench::shortcut("toolbar.run")
                        .map(|k| SharedString::from(key_label(&k))),
                    store::trigger_run,
                )
                .disabled(store::build_busy)
                .into_element(),
                icon_menu_action(
                    Some(Lucide::Bug),
                    || store::run_action_label("toolbar.debug"),
                    crate::workbench::shortcut("toolbar.debug")
                        .map(|k| SharedString::from(key_label(&k))),
                    store::trigger_debug,
                )
                .disabled(|| store::build_busy() || store::debug_active())
                .into_element(),
                command_menu_action(
                    Some(Lucide::Play),
                    "debugger.launch",
                    crate::windows::launch::open,
                )
                .disabled(|| store::build_busy() || store::debug_active())
                .into_element(),
                context_submenu(
                    Some(Lucide::Bug),
                    tr("debugger.actions"),
                    [
                        command_menu_action(
                            Some(Lucide::StepForward),
                            "panels.debug_step_over",
                            store::debug_step_over,
                        )
                        .disabled(|| !store::can_resume())
                        .into_element(),
                        command_menu_action(
                            Some(Lucide::ArrowDownToLine),
                            "panels.debug_step_into",
                            store::debug_step_into,
                        )
                        .disabled(|| !store::can_resume())
                        .into_element(),
                        command_menu_action(
                            Some(Lucide::Sparkles),
                            "debugger.smart",
                            store::smart_step,
                        )
                        .disabled(|| !store::can_resume())
                        .into_element(),
                        command_menu_action(
                            Some(Lucide::ArrowUpFromLine),
                            "panels.debug_step_out",
                            store::debug_step_out,
                        )
                        .disabled(|| !store::can_resume())
                        .into_element(),
                        command_menu_action(
                            Some(Lucide::Play),
                            "debugger.resume",
                            store::debug_continue,
                        )
                        .disabled(|| !store::can_resume())
                        .into_element(),
                        command_menu_action(
                            Some(Lucide::LocateFixed),
                            "debugger.cursor",
                            store::run_to_cursor,
                        )
                        .disabled(|| !store::can_resume())
                        .into_element(),
                        command_menu_action(
                            Some(Lucide::Zap),
                            "debugger.force_cursor",
                            store::force_to_cursor,
                        )
                        .disabled(|| !store::can_resume())
                        .into_element(),
                        command_menu_action(
                            Some(Lucide::Pause),
                            "panels.debug_pause",
                            store::debug_pause,
                        )
                        .disabled(|| !store::can_pause())
                        .into_element(),
                    ],
                )
                .into_element(),
                context_submenu(
                    Some(Lucide::CircleDot),
                    tr("debugger.toggle_point"),
                    [
                        command_menu_action(
                            Some(Lucide::CircleDot),
                            "debugger.line",
                            crate::windows::breakpoints::toggle,
                        )
                        .disabled(|| store::active_file_index().is_none())
                        .into_element(),
                        command_menu_action(
                            Some(Lucide::CircleCheck),
                            "debugger.toggle",
                            crate::windows::breakpoints::toggle_enabled,
                        )
                        .disabled(|| store::active_file_index().is_none())
                        .into_element(),
                    ],
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::FlaskConical),
                    "testing.run_all",
                    store::testing::run_all,
                )
                .disabled(|| !store::testing::can_run())
                .into_element(),
                command_menu_action(
                    Some(Lucide::RotateCw),
                    "testing.rerun",
                    store::testing::rerun_failed,
                )
                .disabled(|| !store::testing::can_rerun())
                .into_element(),
                command_menu_action(
                    Some(Lucide::ChartNoAxesColumn),
                    "testing.with_coverage",
                    store::testing::run_coverage,
                )
                .disabled(|| !store::testing::can_cover())
                .into_element(),
                command_menu_action(
                    Some(Lucide::Link),
                    "attach.menu",
                    crate::windows::attach::open,
                )
                .disabled(|| store::build_busy() || store::debug_active())
                .into_element(),
                command_menu_action(
                    Some(Lucide::FileBox),
                    "debugger.dump",
                    crate::windows::debug_targets::core,
                )
                .disabled(|| store::build_busy() || store::debug_active())
                .into_element(),
                command_menu_action(
                    Some(Lucide::Smartphone),
                    "debugger.multiple",
                    crate::windows::debug_targets::devices,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::CircleDot),
                    "debugger.view",
                    crate::windows::breakpoints::open,
                )
                .into_element(),
                command_menu_action(Some(Lucide::Zap), "debugger.apply", store::apply_changes)
                    .disabled(|| !store::can_reload())
                    .into_element(),
                command_menu_action(
                    Some(Lucide::Square),
                    "panels.debug_stop",
                    store::stop_debugging,
                )
                .disabled(|| !store::can_stop_debugging())
                .into_element(),
                command_menu_action(
                    Some(Lucide::SlidersHorizontal),
                    "run_config.edit",
                    profiles::open,
                )
                .into_element(),
                crate::plugins::main_menu("menu.run"),
                crate::plugins::native_tools(true),
            ],
        ),
        (
            Lucide::Wrench,
            "menu.tools",
            vec![
                command_menu_action(
                    Some(Lucide::Gauge),
                    "quality.title",
                    crate::panels::quality::open,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::Puzzle),
                    "plugins.title",
                    crate::plugins::open_manager,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::GitCommitHorizontal),
                    "vcs.commit_tab",
                    crate::plugins::vcs::open,
                )
                .into_element(),
                command_menu_action(Some(Lucide::GitGraph), "vcs.open", || {
                    crate::plugins::vcs::graph::open(None)
                })
                .into_element(),
                crate::plugins::tool_windows(),
                menu_divider().into_element(),
                command_menu_action(
                    Some(Lucide::Wrench),
                    "menu.sdk_settings",
                    store::open_toolchain_settings,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::MonitorSmartphone),
                    "menu.open_device_manager",
                    store::open_device_window,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::FolderOpen),
                    "device_tools.files",
                    crate::windows::device::open_files,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::Smartphone),
                    "device_tools.mirror",
                    crate::windows::device::open_mirror,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::RefreshCw),
                    "migration.title",
                    store::migration::open,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::Package),
                    "menu.open_ohpm",
                    store::open_ohpm_window,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::RefreshCw),
                    "menu.refresh_devices",
                    store::refresh_devices,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::Eye),
                    "menu.open_previewer",
                    store::trigger_preview,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::Activity),
                    "menu.open_profiler",
                    store::trigger_profiler,
                )
                .into_element(),
                menu_divider().into_element(),
                context_submenu(
                    Some(Lucide::Globe),
                    tr("menu.language"),
                    LanguageOption::ALL.into_iter().map(|lang| {
                        icon_menu_check_action(
                            move || store::ui_language() == lang,
                            lang.native_name(),
                            move || {
                                store::set_ui_language(lang);
                            },
                        )
                        .into_element()
                    }),
                )
                .into_element(),
                context_submenu(
                    Some(Lucide::ScrollText),
                    tr("menu.log_level"),
                    [
                        (LogRecordLevel::Error, "welcome.log_error"),
                        (LogRecordLevel::Warning, "welcome.log_warning"),
                        (LogRecordLevel::Info, "welcome.log_info"),
                    ]
                    .into_iter()
                    .map(|(lvl, key)| {
                        icon_menu_check_action(
                            move || store::log_level() == lvl,
                            tr(key),
                            move || {
                                store::set_log_level(lvl);
                            },
                        )
                        .into_element()
                    }),
                )
                .into_element(),
                crate::plugins::main_menu("menu.tools"),
                crate::plugins::native_tools(false),
            ],
        ),
        (
            Lucide::BookOpen,
            "menu.help",
            vec![
                command_menu_action(
                    Some(Lucide::BookOpen),
                    "welcome.learn",
                    crate::welcome::show_learn,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::RefreshCw),
                    "maintenance.check",
                    crate::maintenance::manual_check,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::ScrollText),
                    "maintenance.logs",
                    crate::maintenance::logs,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::Download),
                    "maintenance.export",
                    crate::maintenance::export,
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::ExternalLink),
                    "maintenance.issue",
                    crate::maintenance::report,
                )
                .into_element(),
                context_submenu(
                    Some(Lucide::Activity),
                    tr("maintenance.tools"),
                    [
                        command_menu_action(
                            Some(Lucide::Activity),
                            "health.title",
                            crate::welcome::show_diagnostics,
                        )
                        .into_element(),
                        command_menu_action(
                            Some(Lucide::Puzzle),
                            "maintenance.plugins",
                            crate::plugins::show_diagnosis,
                        )
                        .into_element(),
                    ],
                )
                .into_element(),
                command_menu_action(
                    Some(Lucide::Cpu),
                    "maintenance.memory_settings",
                    crate::maintenance::open_system,
                )
                .into_element(),
                crate::plugins::main_menu("menu.help"),
            ],
        ),
    ]
}

fn main_menu(icon: Lucide) -> impl IntoElement {
    crate::controls::icon_menu(icon, "menu.main", 30.).children(menu_groups().into_iter().map(
        |(group_icon, label, items)| {
            context_submenu(Some(group_icon), tr(label), items).into_element()
        },
    ))
}

fn toolbar_action(icon: Lucide, key: &'static str, on_press: fn()) -> nsh_base::ButtonElement {
    nsh_base::button()
        .test_id(key)
        .accessibility_label(tr(key))
        .tooltip(hint_tooltip_with_shortcut(key))
        .on_press(on_press)
        .cursor_pointer()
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

fn separator() -> View {
    view().w(px(1.)).h(px(18.)).mx_1().bg(|| theme().border)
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

fn project_menu(room: Memo<f32>) -> impl IntoElement {
    crate::controls::popup_menu()
        .trigger(
            view()
                .test_id("toolbar.project")
                .accessible(true)
                .focusable(true)
                .cursor_pointer()
                .min_w(px(0.))
                .overflow_hidden()
                .max_w(move || px(((room.get() - 540.) * 0.5).clamp(100., 200.)))
                .h(px(30.))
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
                .child(
                    view()
                        .w(px(20.))
                        .h(px(20.))
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .bg(|| theme().color("project-badge").unwrap_or(theme().primary))
                        .child(
                            text(|| {
                                store::project_name()
                                    .chars()
                                    .next()
                                    .unwrap_or('·')
                                    .to_uppercase()
                                    .to_string()
                            })
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(|| theme().primary_foreground),
                        ),
                )
                .child(
                    text(store::project_name)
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
                store::project_name(),
                store::current_project_root().display().to_string().into(),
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
            store::create_project_stub,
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

fn menu_bar_row() -> impl IntoElement {
    // Measure the content after NSH reserves the native window controls.
    let available = signal(0.);
    let mac = nsh_core::element::apple_keys();
    let menu_width = signal(0.);
    let room = computed(move || available.get() - menu_width.get());
    let expanded = move || {
        let menu_width = if store::ui_language() == LanguageOption::Ru {
            1420.
        } else {
            1200.
        };
        available.get() >= menu_width
    };
    crate::controls::viewport::title_bar(40.)
        .bg(|| theme().sidebar)
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            view()
                .test_id("workspace-toolbar")
                .on_layout(move |bounds: &Bounds<Points>| available.set(bounds.size.width.0))
                .flex_1()
                .min_w(px(0.))
                .px_2()
                .flex_row()
                .items_center()
                .gap_1()
                .child(when(
                    move || !mac,
                    move || {
                        view()
                            .flex_shrink_0()
                            .on_layout(move |bounds: &Bounds<Points>| {
                                menu_width.set(bounds.size.width.0)
                            })
                            .child(
                                when(expanded, || {
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .pr_1()
                                        .child(app_icon(19.))
                                        .children(menu_groups().into_iter().map(
                                            |(_, label, items)| {
                                                top_menu(tr(label), items).into_element()
                                            },
                                        ))
                                        .child(separator())
                                })
                                .otherwise(|| main_menu(Lucide::Menu)),
                            )
                    },
                ))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(project_menu(room))
                        .child(when(
                            move || room.get() >= 640.,
                            move || crate::plugins::vcs::branch_menu(room),
                        )),
                )
                .child(crate::plugins::command_menu("toolbar"))
                .child(
                    when(
                        move || room.get() < 640.,
                        move || {
                            view()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(device_menu(
                                    move || px((room.get() - 224.).clamp(55., 150.)),
                                ))
                                .child(run_actions())
                        },
                    )
                    .otherwise(move || run_toolbar(room)),
                )
                .child(when(move || mac, || main_menu(Lucide::EllipsisVertical)))
                .child(when(
                    move || room.get() >= 920.,
                    || {
                        view()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child(separator())
                            .child(toolbar_action(
                                Lucide::FolderCog,
                                "signing.structure",
                                crate::windows::signing::open_structure,
                            ))
                            .child(toolbar_action(
                                Lucide::Search,
                                "workbench.everywhere",
                                crate::plugins::open_everywhere,
                            ))
                            .child(toolbar_action(
                                Lucide::Settings,
                                "menu.settings",
                                store::open_preferences,
                            ))
                    },
                )),
        )
}

/// 路径中段可省略，始终为当前文件保留空间。
fn breadcrumbs() -> impl IntoElement {
    let path = computed(store::breadcrumb_segments);
    let capacity = signal(3_usize);
    view()
        .test_id("workspace-path")
        .on_layout(move |bounds: &Bounds<Points>| {
            // 每段预留约 64 px，收起中间目录时保留项目名、省略图标和文件名。
            capacity.set(((bounds.size.width.0 / 64.0) as usize).max(3));
        })
        .tooltip(hint_tooltip(move || {
            let file = store::active_file_index()
                .map(|idx| std::path::PathBuf::from(store::tab_path(idx).as_str()))
                .unwrap_or_else(store::current_project_root);
            SharedString::from(open_deveco_core::path::display_path(&file))
        }))
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .flex_row()
        .items_center()
        .gap_1()
        .child(dynamic(move || {
            let parts = path.get();
            let hidden = parts.len().saturating_sub(capacity.get());
            let mut row = view().flex_1().min_w(px(0.)).flex_row().items_center();
            let mut directory = String::new();
            let mut collapsed_dirs = Vec::new();
            let mut inserted_collapsed = false;
            for (i, (name, is_file)) in parts.into_iter().enumerate() {
                if i > 0 && !is_file {
                    if !directory.is_empty() {
                        directory.push('/');
                    }
                    directory.push_str(&name);
                }
                if i > 0 && i <= hidden {
                    if !is_file {
                        collapsed_dirs.push((name, SharedString::from(directory.clone())));
                    }
                    if i == hidden && !collapsed_dirs.is_empty() {
                        row = row
                            .child(lucide_icon(Lucide::ChevronRight, 12., || {
                                color(theme().muted_foreground)
                            }))
                            .child(crate::editor::status::collapsed_segment(
                                collapsed_dirs.clone(),
                            ));
                        inserted_collapsed = true;
                    }
                    continue;
                }
                if i > 0 && (!inserted_collapsed || i > hidden) {
                    row = row.child(lucide_icon(Lucide::ChevronRight, 12., || {
                        color(theme().muted_foreground)
                    }));
                }
                let parent = (!directory.is_empty()).then(|| directory.clone().into());
                row = row.child(crate::editor::status::segment(
                    name,
                    parent,
                    is_file,
                    i == 0,
                ));
            }
            row
        }))
}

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
        toolbar_action(icon, key, run)
            .disabled(store::build_busy)
            .style_when(store::build_busy, |s| s.opacity(0.38))
    })
}

fn build_menu() -> impl IntoElement {
    when(
        move || {
            matches!(
                store::activity(),
                Some(Activity::Build(_) | Activity::Native(_))
            )
        },
        || {
            view()
                .test_id("toolbar.build.progress")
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
    .otherwise(|| {
        let mut menu = popup_menu()
            .offset(px(4.))
            .popup_style(|s| {
                s.p_1()
                    .min_w(px(248.))
                    .rounded(|| theme().radius)
                    .bg(|| theme().popover)
                    .border_1()
                    .border_color(|| theme().border)
                    .shadow_md()
            })
            .trigger(
                view()
                    .test_id("toolbar.build")
                    .accessible(true)
                    .focusable(true)
                    .label(tr("toolbar.build"))
                    .cursor_pointer()
                    .h(px(30.))
                    .px_1p5()
                    .flex_row()
                    .items_center()
                    .gap_0p5()
                    .rounded(|| theme().radius)
                    .hover(|s| s.bg(|| theme().accent))
                    .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                    .tooltip(hint_tooltip_with_shortcut("toolbar.build"))
                    .disabled(store::build_busy)
                    .style_when(store::build_busy, |s| s.opacity(0.38))
                    .child(lucide_icon(Lucide::Hammer, 16.5, || {
                        color(theme().sidebar_foreground)
                    }))
                    .child(lucide_icon(Lucide::ChevronDown, 10., || {
                        color(theme().muted_foreground)
                    })),
            )
            .child(project_menu_heading("toolbar.build_menu"))
            .child(
                icon_menu_action(
                    Some(Lucide::Hammer),
                    || {
                        SharedString::from(format!(
                            "{} '{}'",
                            nsh_core::t!("toolbar.build_module"),
                            store::selected_module_label()
                        ))
                    },
                    crate::workbench::shortcut("menu.build_target")
                        .map(|keys| SharedString::from(key_label(&keys))),
                    store::trigger_build,
                )
                .disabled(store::build_busy),
            )
            .child(context_submenu(
                Some(Lucide::Package),
                tr("run_config.build_as"),
                BuildTarget::ALL.map(|target| {
                    icon_menu_action(
                        Some(Lucide::Package),
                        target.as_str().to_uppercase(),
                        None,
                        move || store::build_as(target),
                    )
                    .disabled(store::build_busy)
                    .into_element()
                }),
            ))
            .child(
                command_menu_action(
                    Some(Lucide::RefreshCw),
                    "menu.sync_project",
                    store::trigger_sync,
                )
                .disabled(store::build_busy),
            )
            .child(menu_divider());
        for item in build_packaging_and_analysis_items() {
            menu = menu.child(item);
        }
        menu.child(native_actions())
    })
}

fn run_toolbar(available: Memo<f32>) -> impl IntoElement {
    view()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap_0p5()
        .child(task_action(
            Lucide::RefreshCw,
            "toolbar.sync",
            store::trigger_sync,
            |job| matches!(job, Some(Activity::Sync | Activity::Packages)),
        ))
        .child(build_menu())
        .child(when(store::build_busy, || {
            toolbar_action(
                Lucide::Square,
                "panels.build_cancel",
                store::cancel_active_build,
            )
            .disabled(store::cancelling)
            .style_when(store::cancelling, |s| s.opacity(0.4))
        }))
        .child(separator())
        .child(module_config_menu())
        .child(device_menu(move || {
            px(((available.get() - 800.) * 0.50 + 144.).clamp(120., 420.))
        }))
        .child(run_actions())
        .child(
            toolbar_action(Lucide::RotateCw, "debugger.apply", store::apply_changes)
                .disabled(|| !store::can_reload())
                .style_when(|| !store::can_reload(), |s| s.opacity(0.38)),
        )
        .child(variant_menu())
        .child(toolbar_action(
            Lucide::ShieldCheck,
            "toolbar.lint",
            store::trigger_lint,
        ))
}

fn run_actions() -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_0p5()
        .child(task_action(
            Lucide::Play,
            "toolbar.run",
            store::trigger_run,
            |job| job == Some(Activity::Run),
        ))
        .child(
            when(
                || store::debug_active() && store::activity() != Some(Activity::Debug),
                || {
                    view()
                        .flex_row()
                        .items_center()
                        .gap_0p5()
                        .child(
                            when(store::can_resume, || {
                                toolbar_action(
                                    Lucide::Play,
                                    "panels.debug_continue",
                                    store::debug_continue,
                                )
                            })
                            .otherwise(|| {
                                toolbar_action(
                                    Lucide::Pause,
                                    "panels.debug_pause",
                                    store::debug_pause,
                                )
                                .disabled(|| !store::can_pause())
                            }),
                        )
                        .child(toolbar_action(
                            Lucide::Square,
                            "panels.debug_stop",
                            store::stop_debugging,
                        ))
                },
            )
            .otherwise(|| {
                task_action(Lucide::Bug, "toolbar.debug", store::trigger_debug, |job| {
                    job == Some(Activity::Debug)
                })
            }),
        )
}

fn toolbar_pill_trigger(
    id: &'static str,
    max_width: impl Fn() -> Points + Copy + 'static,
    hint: impl IntoReactive<SharedString>,
    leading: impl IntoElement,
    label: impl IntoReactive<SharedString>,
) -> View {
    view()
        .test_id(id)
        .accessible(true)
        .focusable(true)
        .cursor_pointer()
        .h(px(28.))
        .max_w(max_width)
        .overflow_hidden()
        .px_2()
        .flex_row()
        .items_center()
        .gap_1p5()
        .rounded(|| theme().radius)
        .bg(|| theme().card.opacity(0.65))
        .border_1()
        .border_color(|| theme().border)
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .tooltip(hint_tooltip(hint))
        .child(leading)
        .child(
            text(label)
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
    nsh_base::button()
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
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .tooltip(hint_tooltip(tip))
        .child(lucide_icon(icon, 13., move || color(tint())))
}

fn popup_row_action(
    icon: Lucide,
    tint: impl Fn() -> AdaptiveColor + Copy + 'static,
    label: impl IntoReactive<SharedString>,
    shortcut: Option<SharedString>,
    disabled: impl Fn() -> bool + Copy + 'static,
    shown: Signal<bool>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    nsh_base::button()
        .disabled(disabled)
        .on_press(move || {
            shown.set(false);
            on_press();
        })
        .h(px(27.))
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
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(|| theme().popover_foreground),
                ),
        )
        .when_some(shortcut.filter(|s| !s.is_empty()), |v, keys| {
            v.child(
                text(keys)
                    .text_size(px(11.))
                    .text_color(|| theme().muted_foreground),
            )
        })
}

fn popup_command_action(
    icon: Lucide,
    key: &'static str,
    disabled: impl Fn() -> bool + Copy + 'static,
    shown: Signal<bool>,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let shortcut = crate::controls::command_shortcut_label(key);
    popup_row_action(
        icon,
        || theme().muted_foreground,
        tr(key),
        (!shortcut.is_empty()).then_some(shortcut),
        disabled,
        shown,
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
    let devices = computed(store::devices);
    let shown = signal(false);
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
    popup(Placement::Bottom)
        .align(Align::Start)
        .open(move || Some(shown.get()))
        .on_open_change(move |event: &nsh_base::PopoverEvent| {
            if let nsh_base::PopoverEvent::OpenChange(v, _) = event {
                shown.set(*v);
            }
        })
        .trigger(toolbar_pill_trigger(
            "toolbar.device",
            max_width,
            store::device_summary,
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(view().w(px(6.)).h(px(6.)).rounded_full().bg(move || {
                    if has_online.get() {
                        crate::theme::success()
                    } else {
                        theme().muted_foreground.opacity(0.45)
                    }
                }))
                .child(lucide_icon(active_icon, 14.5, || {
                    color(theme().muted_foreground)
                })),
            store::device_summary,
        ))
        .child(when(
            move || shown.get(),
            move || {
                view()
                    .w(px(332.))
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
                        let unavailable_devs: Vec<_> = all
                            .iter()
                            .filter(|d| d.state != DeviceState::Online)
                            .collect();

                        let mut items = Vec::new();
                        items.push(project_menu_heading("inline.running").into_element());
                        if online_devs.is_empty() {
                            items.push(
                                view()
                                    .h(px(30.))
                                    .px_2()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(lucide_icon(Lucide::Unplug, 14., || {
                                        color(theme().muted_foreground)
                                    }))
                                    .child(
                                        text(tr("status.no_hdc_device"))
                                            .text_size(px(12.))
                                            .text_color(|| theme().muted_foreground),
                                    )
                                    .into_element(),
                            );
                        } else {
                            for device in online_devs {
                                let id = device.id.clone();
                                let selected = targets.contains(&id);
                                let title = if device.name.is_empty() {
                                    id.clone()
                                } else {
                                    device.name.clone()
                                };
                                let subtitle = (title != id).then_some(id.clone());
                                let icon = device_form_icon(&device.name, &device.id, None);
                                items.push(
                                    nsh_base::button()
                                        .on_press(move || {
                                            shown.set(false);
                                            store::select_device(id.clone());
                                        })
                                        .h(px(38.))
                                        .w_full()
                                        .px_2()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .rounded(px(4.))
                                        .cursor_pointer()
                                        .bg(move || item_background(selected, false))
                                        .hover(move |s| {
                                            s.bg(move || item_background(selected, true))
                                        })
                                        .focus_visible(|s| {
                                            s.outline(px(2.)).outline_color(|| theme().ring)
                                        })
                                        .child(view().w(px(14.)).items_center().child(when(
                                            move || selected,
                                            || {
                                                lucide_icon(Lucide::Check, 13.5, || {
                                                    color(theme().ring)
                                                })
                                            },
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
                                                .when_some(subtitle, |v, sub| {
                                                    v.child(
                                                        text(sub)
                                                            .w_full()
                                                            .truncate()
                                                            .text_size(px(11.))
                                                            .text_color(|| {
                                                                theme().muted_foreground
                                                            }),
                                                    )
                                                }),
                                        )
                                        .child(badge_pill(
                                            tr("panels.device_online"),
                                            crate::theme::success,
                                        ))
                                        .into_element(),
                                );
                            }
                        }

                        if !unavailable_devs.is_empty() {
                            items.push(project_menu_heading("inline.unavailable").into_element());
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
                                        .h(px(30.))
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
                        }

                        let emulators = store::emulator::instances();
                        if !emulators.is_empty() {
                            items.push(menu_divider().into_element());
                            items.push(project_menu_heading("inline.emulators").into_element());
                            for emulator in emulators {
                                let emu_id = emulator.id.clone();
                                let kind_icon = device_form_icon(
                                    &emulator.spec.name,
                                    &emulator.id,
                                    Some(&emulator.spec.kind),
                                );
                                let status_key = match emulator.status {
                                    EmulatorStatus::Running => "emulator.running",
                                    EmulatorStatus::Starting => "emulator.starting",
                                    EmulatorStatus::Stopping => "emulator.stopping",
                                    EmulatorStatus::Error => "emulator.error",
                                    EmulatorStatus::Stopped => "emulator.stopped",
                                };
                                let running = emulator.status == EmulatorStatus::Running;
                                let ready = matches!(
                                    emulator.status,
                                    EmulatorStatus::Stopped | EmulatorStatus::Error
                                );
                                let for_controls = emulator.clone();
                                let start_id = emu_id.clone();
                                let cold_id = emu_id.clone();
                                let stop_id = emu_id.clone();
                                items.push(
                                    view()
                                        .h(px(36.))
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
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap_1()
                                                .when(running, |v| {
                                                    v.child(inline_mini_button(
                                                        Lucide::SlidersHorizontal,
                                                        || theme().muted_foreground,
                                                        tr("extended.title"),
                                                        store::emulator::busy,
                                                        move || {
                                                            shown.set(false);
                                                            store::open_device_window();
                                                            store::emulator::action(
                                                                for_controls.clone(),
                                                                store::emulator::Page::Controls,
                                                            );
                                                        },
                                                    ))
                                                    .child(inline_mini_button(
                                                        Lucide::Square,
                                                        || theme().destructive,
                                                        tr("emulator.stop"),
                                                        store::emulator::busy,
                                                        move || {
                                                            shown.set(false);
                                                            store::emulator::execute(
                                                                EmulatorCommand::Stop(
                                                                    stop_id.clone(),
                                                                ),
                                                            );
                                                        },
                                                    ))
                                                })
                                                .when(!running, |v| {
                                                    v.child(inline_mini_button(
                                                        Lucide::Play,
                                                        || crate::icons::Tone::Success.color(),
                                                        tr("emulator.start"),
                                                        move || !ready || store::emulator::busy(),
                                                        move || {
                                                            shown.set(false);
                                                            store::emulator::start(
                                                                start_id.clone(),
                                                                false,
                                                            );
                                                        },
                                                    ))
                                                    .child(inline_mini_button(
                                                        Lucide::RotateCw,
                                                        || theme().muted_foreground,
                                                        tr("emulator.cold"),
                                                        move || !ready || store::emulator::busy(),
                                                        move || {
                                                            shown.set(false);
                                                            store::emulator::start(
                                                                cold_id.clone(),
                                                                true,
                                                            );
                                                        },
                                                    ))
                                                }),
                                        )
                                        .into_element(),
                                );
                            }
                        }
                        items
                    }))
                    .child(menu_divider())
                    .child(project_menu_heading("device_tools.actions"))
                    .child(popup_row_action(
                        Lucide::MonitorSmartphone,
                        || theme().muted_foreground,
                        tr("debugger.multiple"),
                        None,
                        || false,
                        shown,
                        crate::windows::debug_targets::devices,
                    ))
                    .child(popup_row_action(
                        Lucide::Wifi,
                        || theme().muted_foreground,
                        tr("device_tools.connect_wireless"),
                        None,
                        || false,
                        shown,
                        crate::windows::device::open_online_manager,
                    ))
                    .child(popup_row_action(
                        Lucide::Smartphone,
                        || theme().muted_foreground,
                        tr("device_tools.mirror"),
                        None,
                        || false,
                        shown,
                        crate::windows::device::open_mirror,
                    ))
                    .child(popup_row_action(
                        Lucide::FolderOpen,
                        || theme().muted_foreground,
                        tr("device_tools.files"),
                        None,
                        || false,
                        shown,
                        crate::windows::device::open_files,
                    ))
                    .child(menu_divider())
                    .child(popup_row_action(
                        Lucide::RefreshCw,
                        || theme().muted_foreground,
                        tr("panels.refresh_devices"),
                        None,
                        store::devices_refreshing,
                        shown,
                        store::refresh_devices,
                    ))
                    .child(popup_row_action(
                        Lucide::Wrench,
                        || theme().muted_foreground,
                        tr("device_tools.troubleshoot"),
                        None,
                        || false,
                        shown,
                        crate::windows::device::open_online_manager,
                    ))
                    .child(popup_command_action(
                        Lucide::Settings2,
                        "menu.open_device_manager",
                        || false,
                        shown,
                        store::open_device_window,
                    ))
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

fn module_config_menu() -> impl IntoElement {
    let configs = computed(profiles::summaries);
    let shown = signal(false);
    let trigger_icon = move || {
        if matches!(store::active_target(), BuildTarget::Har | BuildTarget::Hsp) {
            Lucide::Package
        } else {
            Lucide::AppWindow
        }
    };
    popup(Placement::Bottom)
        .align(Align::Start)
        .open(move || Some(shown.get()))
        .on_open_change(move |event: &nsh_base::PopoverEvent| {
            if let nsh_base::PopoverEvent::OpenChange(v, _) = event {
                shown.set(*v);
            }
        })
        .trigger(toolbar_pill_trigger(
            "toolbar.run_config",
            || px(140.),
            move || {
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
        ))
        .child(when(
            move || shown.get(),
            move || {
                view()
                    .w(px(304.))
                    .p_1()
                    .flex_col()
                    .gap_0p5()
                    .child(project_menu_heading("run_config.group"))
                    .child(dynamic(move || {
                        configs
                            .get()
                            .into_iter()
                            .map(|cfg| {
                                let idx = cfg.index;
                                let active = cfg.active;
                                let kind_icon =
                                    if matches!(cfg.target, BuildTarget::Har | BuildTarget::Hsp) {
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
                                view()
                                    .h(px(36.))
                                    .w_full()
                                    .px_1p5()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .rounded(px(4.))
                                    .bg(move || item_background(active, false))
                                    .hover(move |s| s.bg(move || item_background(active, true)))
                                    .child(
                                        nsh_base::button()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .h_full()
                                            .flex_row()
                                            .items_center()
                                            .justify_start()
                                            .gap_2()
                                            .cursor_pointer()
                                            .on_press(move || {
                                                shown.set(false);
                                                profiles::choose(idx);
                                            })
                                            .child(view().w(px(14.)).items_center().child(when(
                                                move || active,
                                                || {
                                                    lucide_icon(Lucide::Check, 13.5, || {
                                                        color(theme().ring)
                                                    })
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
                                                    .child(
                                                        text(cfg.name)
                                                            .w_full()
                                                            .truncate()
                                                            .text_size(px(12.5))
                                                            .font_weight(if active {
                                                                FontWeight::SEMIBOLD
                                                            } else {
                                                                FontWeight::MEDIUM
                                                            })
                                                            .text_color(|| {
                                                                theme().popover_foreground
                                                            }),
                                                    )
                                                    .child(
                                                        text(subtitle)
                                                            .w_full()
                                                            .truncate()
                                                            .text_size(px(11.))
                                                            .text_color(|| {
                                                                theme().muted_foreground
                                                            }),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_0p5()
                                            .child(inline_mini_button(
                                                Lucide::Play,
                                                || crate::icons::Tone::Success.color(),
                                                tr("toolbar.run"),
                                                store::build_busy,
                                                move || {
                                                    shown.set(false);
                                                    store::run_config(idx);
                                                },
                                            ))
                                            .child(inline_mini_button(
                                                Lucide::Bug,
                                                || crate::icons::Tone::Success.color(),
                                                tr("toolbar.debug"),
                                                || store::build_busy() || store::debug_active(),
                                                move || {
                                                    shown.set(false);
                                                    store::debug_config(idx);
                                                },
                                            ))
                                            .child(inline_mini_button(
                                                Lucide::SlidersHorizontal,
                                                || theme().muted_foreground,
                                                tr("run_config.edit"),
                                                || false,
                                                move || {
                                                    shown.set(false);
                                                    store::edit_config(idx);
                                                },
                                            )),
                                    )
                                    .into_element()
                            })
                            .collect::<Vec<_>>()
                    }))
                    .child(menu_divider())
                    .child(project_menu_heading("run_config.quick_actions"))
                    .child(popup_command_action(
                        Lucide::ChartNoAxesColumn,
                        "testing.with_coverage",
                        || !store::testing::can_cover(),
                        shown,
                        store::testing::run_coverage,
                    ))
                    .child(popup_command_action(
                        Lucide::Play,
                        "debugger.launch",
                        || store::build_busy() || store::debug_active(),
                        shown,
                        crate::windows::launch::open,
                    ))
                    .child(popup_command_action(
                        Lucide::Link,
                        "attach.menu",
                        || store::build_busy() || store::debug_active(),
                        shown,
                        crate::windows::attach::open,
                    ))
                    .child(popup_command_action(
                        Lucide::FileBox,
                        "debugger.dump",
                        || store::build_busy() || store::debug_active(),
                        shown,
                        crate::windows::debug_targets::core,
                    ))
                    .child(menu_divider())
                    .child(project_menu_heading("run_config.manage"))
                    .child(popup_command_action(
                        Lucide::SlidersHorizontal,
                        "run_config.edit",
                        || false,
                        shown,
                        profiles::open,
                    ))
                    .child(popup_row_action(
                        Lucide::Copy,
                        || theme().muted_foreground,
                        tr("run_config.copy"),
                        None,
                        || false,
                        shown,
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
                                        shown,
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
                                        shown,
                                        move || store::native::start(&target, action),
                                    )
                                    .into_element(),
                                );
                            }
                        }
                        extra
                    }))
            },
        ))
}

fn variant_menu() -> impl IntoElement {
    let variants = computed(profiles::variants);
    popup_menu()
        .trigger(
            view()
                .test_id("select-product")
                .accessible(true)
                .focusable(true)
                .cursor_pointer()
                .label(tr("run_config.product_menu"))
                .h(px(28.))
                .px_1p5()
                .gap_1()
                .flex_row()
                .items_center()
                .rounded(|| theme().radius)
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(profiles::summary))
                .child(lucide_icon(Lucide::Layers, 16., || {
                    color(theme().sidebar_foreground)
                }))
                .child(lucide_icon(Lucide::ChevronDown, 11., || {
                    color(theme().muted_foreground)
                })),
        )
        .child(project_menu_heading("run_config.product_menu"))
        .child(dynamic(move || {
            variants
                .get()
                .into_iter()
                .map(|(product, target)| {
                    let mark =
                        profiles::selected_variant(&product, &target).then_some(Lucide::Check);
                    crate::controls::context_menu_action(
                        mark,
                        format!("{product} · {target}"),
                        None,
                        || false,
                        move || profiles::switch_variant(&product, &target),
                    )
                    .into_element()
                })
                .collect::<Vec<_>>()
        }))
        .child(menu_divider())
        .child(dynamic(|| {
            [
                (BuildMode::Debug, "run_config.debug"),
                (BuildMode::Release, "run_config.release"),
            ]
            .into_iter()
            .map(|(mode, key)| {
                crate::controls::context_menu_action(
                    (profiles::mode() == mode).then_some(Lucide::Check),
                    tr(key),
                    None,
                    || false,
                    move || profiles::set_mode(mode.clone()),
                )
                .into_element()
            })
            .collect::<Vec<_>>()
        }))
        .child(icon_menu_action(
            Some(Lucide::ShieldCheck),
            profiles::sign_action,
            None,
            profiles::toggle_sign,
        ))
        .child(menu_divider())
        .child(context_submenu(
            Some(Lucide::Package),
            tr("run_config.build_as"),
            BuildTarget::ALL.map(|target| {
                icon_menu_action(
                    Some(Lucide::Package),
                    target.as_str().to_uppercase(),
                    None,
                    move || store::build_as(target),
                )
                .disabled(store::build_busy)
                .into_element()
            }),
        ))
        .child(
            command_menu_action(Some(Lucide::Eraser), "run_config.clean", store::clean)
                .disabled(store::build_busy),
        )
        .child(
            command_menu_action(Some(Lucide::RotateCw), "run_config.rebuild", store::rebuild)
                .disabled(store::build_busy),
        )
        .child(command_menu_action(
            Some(Lucide::SlidersHorizontal),
            "run_config.edit",
            profiles::open,
        ))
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
    let height = signal(px(660.));
    let stripe = move |content: AnyElement| {
        scroll()
            .w(px(40.))
            .flex_shrink_0()
            .h_full()
            .child(view().w_full().min_h(move || height.get()).child(content))
    };
    view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex_row()
        .on_layout(move |b: &Bounds<Points>| height.set(b.size.height))
        .child(stripe(
            left_tool_stripe(left_focus, dock_focus).into_element(),
        ))
        .child(
            view().flex_1().h_full().min_w(px(0.)).child(
                v_resizable()
                    .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                    .child(
                        resizable_panel()
                            .visible(|| !store::bottom_panel_maximized())
                            .min_size(move || px((height.get().0 * 0.46).min(165.)))
                            .child(main_workspace_row(left, right)),
                    )
                    .child(
                        resizable_panel()
                            .fixed(|| !store::bottom_panel_maximized())
                            .visible(store::show_bottom_panel)
                            .size(|| px(store::session::sizes().bottom.unwrap_or(232.)))
                            .on_resize(|v: &Points| {
                                store::session::resized(|s| s.bottom = Some(v.0))
                            })
                            .min_size(move || px((height.get().0 * 0.45).min(140.)))
                            .child(bottom_dock().test_id("workspace-dock").element_ref(&dock)),
                    ),
            ),
        )
        .child(stripe(right_tool_stripe(right_focus).into_element()))
}

/// Project, editor and preview share the space above the tool window.
fn main_workspace_row(left: ElementRef, right: ElementRef) -> impl IntoElement {
    // 两侧固定面板的常规宽度加上编辑器最小宽度为 812pt，另留两条分隔线。
    let available = signal(900.0_f32);
    let project_width = signal(None::<Points>);
    let preview_width = signal(px(300.));
    let single = move || available.get() < 500.;
    let limit = move |regular: f32, narrow: f32| {
        Some(px(if single() {
            available.get()
        } else if available.get() < 814. && store::show_left_sidebar() && store::show_right_panel()
        {
            narrow
        } else {
            regular.min(available.get() - 260.)
        }))
    };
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
                    let width = bounds.size.width.0;
                    if width > 0. && project_width.get_untracked().is_none() {
                        project_width.set(Some(px((width * 0.35).clamp(252., 462.))));
                        preview_width.set(px((width * 0.35).clamp(268., 462.)));
                    }
                    if width > 0. {
                        available.set(width);
                        store::compact_workspace(width < 710.);
                    }
                })
                .child(
                    h_resizable()
                        .handle_class("bg-border group-hover:bg-primary group-active:bg-primary")
                        .child(
                            resizable_panel()
                                .visible(store::show_left_sidebar)
                                .fixed(true)
                                .size(move || {
                                    store::session::sizes()
                                        .left
                                        .map(px)
                                        .or(project_width.get())
                                        .or(Some(px(252.)))
                                })
                                .on_resize(move |v: &Points| {
                                    if available.get_untracked() >= 710. {
                                        store::session::resized(|s| s.left = Some(v.0))
                                    }
                                })
                                .min_size(move || px(if single() { available.get() } else { 210. }))
                                .max_size(move || limit(480., 224.))
                                .child(
                                    left_explorer_panel()
                                        .test_id("workspace-left")
                                        .element_ref(&left),
                                ),
                        )
                        .child(
                            resizable_panel()
                                .visible(move || {
                                    !single()
                                        || !(store::show_left_sidebar()
                                            || store::show_right_panel())
                                })
                                .min_size(move || px(available.get().min(260.)))
                                .child(
                                    when(
                                        crate::plugins::vcs::has_detail,
                                        crate::plugins::vcs::detail,
                                    )
                                    .otherwise(editor_pane),
                                ),
                        )
                        .child(
                            resizable_panel()
                                .visible(store::show_right_panel)
                                .fixed(true)
                                .on_resize(move |v: &Points| {
                                    if available.get_untracked() >= 710. {
                                        store::session::resized(|s| s.right = Some(v.0))
                                    }
                                })
                                .size(move || {
                                    if store::active_right_tab() == RightPanelTab::Database {
                                        px(store::session::sizes().right.unwrap_or(510.))
                                    } else if let Some(width) = store::session::sizes().right {
                                        px(width)
                                    } else if store::active_right_tab() == RightPanelTab::Kits {
                                        px(464.)
                                    } else if matches!(
                                        store::active_right_tab(),
                                        RightPanelTab::Assistant | RightPanelTab::AppAnalyzer
                                    ) {
                                        px(440.)
                                    } else if matches!(
                                        store::active_right_tab(),
                                        RightPanelTab::Previewer | RightPanelTab::DeviceFiles
                                    ) {
                                        preview_width.get()
                                    } else {
                                        px(300.)
                                    }
                                })
                                .min_size(move || px(if single() { available.get() } else { 220. }))
                                .max_size(move || {
                                    let max =
                                        if store::active_right_tab() == RightPanelTab::Database {
                                            900.
                                        } else {
                                            560.
                                        };
                                    limit(max, 268.)
                                })
                                .child(
                                    right_auxiliary_panel()
                                        .test_id("workspace-right")
                                        .element_ref(&right),
                                ),
                        ),
                ),
        )
}

fn bottom_tab_available(tab: BottomTab) -> bool {
    match tab {
        BottomTab::Reports => store::has_report(),
        BottomTab::ApiChange => store::migration::visible(),
        BottomTab::CodeLinter => store::inspection::linter::visible(),
        _ => true,
    }
}

fn bottom_tab_active(tab: BottomTab) -> bool {
    if tab == BottomTab::Git {
        crate::plugins::vcs::graph::visible()
    } else {
        store::show_bottom_panel() && store::active_bottom_tab() == tab
    }
}

fn toggle_bottom_tab(tab: BottomTab) {
    if tab == BottomTab::Git {
        crate::plugins::vcs::graph::toggle();
    } else {
        store::select_bottom_stripe_tab(tab);
    }
}

fn more_tools_button() -> impl IntoElement {
    let shown = signal(false);
    let stripe_tool_row = move |icon: Lucide,
                                key: &'static str,
                                active: bool,
                                open: Box<dyn Fn()>,
                                shown: Signal<bool>| {
        let shortcut = crate::controls::command_shortcut_label(key);
        let pinned = move || store::stripe_tool_pinned(key);
        view()
            .h(px(28.))
            .w_full()
            .px_1()
            .flex_row()
            .items_center()
            .gap_1()
            .rounded(px(4.))
            .hover(|s| s.bg(|| theme().accent))
            .child(
                nsh_base::button()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .px_1p5()
                    .flex_row()
                    .items_center()
                    .justify_start()
                    .gap_2()
                    .cursor_pointer()
                    .on_press(move || {
                        shown.set(false);
                        open();
                    })
                    .child(lucide_icon(icon, 14.5, move || {
                        color(if active {
                            theme().ring
                        } else {
                            theme().muted_foreground
                        })
                    }))
                    .child(
                        text(tr(key))
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(|| theme().popover_foreground),
                    )
                    .when(!shortcut.is_empty(), |v| {
                        v.child(
                            text(shortcut)
                                .text_size(px(11.))
                                .text_color(|| theme().muted_foreground),
                        )
                    }),
            )
            .child(
                nsh_base::button()
                    .test_id(&format!("stripe.pin.{key}"))
                    .accessibility_label(move || {
                        if pinned() {
                            tr("stripe.unpin")()
                        } else {
                            tr("stripe.pin")()
                        }
                    })
                    .w(px(24.))
                    .h(px(24.))
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(|| theme().sidebar_primary))
                    .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                    .tooltip(hint_tooltip(move || {
                        if pinned() {
                            tr("stripe.unpin")()
                        } else {
                            tr("stripe.pin")()
                        }
                    }))
                    .on_press(move || store::toggle_stripe_pin(key))
                    .child(lucide_icon(Lucide::Pin, 13.5, move || {
                        color(if pinned() {
                            theme().ring
                        } else {
                            theme().muted_foreground.opacity(0.45)
                        })
                    })),
            )
            .into_element()
    };

    popup(Placement::Right)
        .align(Align::Start)
        .open(move || Some(shown.get()))
        .on_open_change(move |event: &nsh_base::PopoverEvent| {
            if let nsh_base::PopoverEvent::OpenChange(v, _) = event {
                shown.set(*v);
            }
        })
        .trigger(
            view()
                .test_id("stripe.more")
                .accessible(true)
                .focusable(true)
                .label(tr("stripe.more_tools"))
                .cursor_pointer()
                .w(px(30.))
                .h(px(38.))
                .min_h(px(27.))
                .items_center()
                .justify_center()
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(tr("stripe.more_tools")))
                .child(
                    view()
                        .w(px(30.))
                        .h(px(30.))
                        .rounded(px(6.))
                        .items_center()
                        .justify_center()
                        .bg(move || {
                            if shown.get() {
                                theme().sidebar_primary
                            } else {
                                AdaptiveColor::TRANSPARENT
                            }
                        })
                        .hover(|s| s.bg(|| theme().accent))
                        .child(lucide_icon(Lucide::Ellipsis, 18., move || {
                            color(if shown.get() {
                                theme().sidebar_primary_foreground
                            } else {
                                theme().muted_foreground
                            })
                        })),
                ),
        )
        .child(when(
            move || shown.get(),
            move || {
                view()
                    .w(px(284.))
                    .p_1()
                    .flex_col()
                    .gap_1()
                    .child(
                        view()
                            .w_full()
                            .px_2()
                            .py_1()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .border_b_1()
                            .border_color(|| theme().border)
                            .child(
                                text(tr("stripe.more_tools"))
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(|| theme().foreground),
                            )
                            .child(
                                nsh_base::button()
                                    .test_id("stripe.reset")
                                    .on_press(store::reset_stripe_pins)
                                    .h(px(22.))
                                    .px_1p5()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(|| theme().accent))
                                    .focus_visible(|s| {
                                        s.outline(px(2.)).outline_color(|| theme().ring)
                                    })
                                    .child(lucide_icon(Lucide::RotateCcw, 11.5, || {
                                        color(theme().muted_foreground)
                                    }))
                                    .child(
                                        text(tr("stripe.reset"))
                                            .text_size(px(11.5))
                                            .text_color(|| theme().muted_foreground),
                                    ),
                            ),
                    )
                    .child(
                        scroll().max_h(px(400.)).w_full().child(
                            view()
                                .w_full()
                                .flex_col()
                                .child(project_menu_heading("stripe.left_tools"))
                                .child(dynamic(move || {
                                    LeftToolTab::ALL
                                        .into_iter()
                                        .filter(|&tab| {
                                            tab != LeftToolTab::Git
                                                || crate::plugins::vcs::commit_available()
                                        })
                                        .map(|tab| {
                                            let active = store::show_left_sidebar()
                                                && store::active_left_tab() == tab;
                                            let open: Box<dyn Fn()> = if tab == LeftToolTab::Git {
                                                Box::new(crate::plugins::vcs::toggle)
                                            } else {
                                                Box::new(move || store::select_left_stripe_tab(tab))
                                            };
                                            stripe_tool_row(
                                                tab.icon(),
                                                tab.i18n_key(),
                                                active,
                                                open,
                                                shown,
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                }))
                                .child(menu_divider())
                                .child(project_menu_heading("stripe.bottom_tools"))
                                .child(dynamic(move || {
                                    [
                                        BottomTab::BuildOutput,
                                        BottomTab::Debug,
                                        BottomTab::Profiler,
                                        BottomTab::HiLog,
                                        BottomTab::Terminal,
                                        BottomTab::Problems,
                                        BottomTab::Git,
                                        BottomTab::Tests,
                                        BottomTab::Todo,
                                        BottomTab::Inspector,
                                        BottomTab::ScreenMirroring,
                                        BottomTab::References,
                                        BottomTab::CodeLinter,
                                        BottomTab::Operation,
                                        BottomTab::Requestor,
                                        BottomTab::Reports,
                                        BottomTab::ApiChange,
                                    ]
                                    .into_iter()
                                    .filter(|&tab| {
                                        !matches!(
                                            tab,
                                            BottomTab::Reports
                                                | BottomTab::ApiChange
                                                | BottomTab::CodeLinter
                                        ) || bottom_tab_available(tab)
                                    })
                                    .map(|tab| {
                                        stripe_tool_row(
                                            tab.icon(),
                                            tab.i18n_key(),
                                            bottom_tab_active(tab),
                                            Box::new(move || toggle_bottom_tab(tab)),
                                            shown,
                                        )
                                    })
                                    .collect::<Vec<_>>()
                                })),
                        ),
                    )
            },
        ))
}

fn left_tool_stripe(focused: Signal<bool>, dock: Signal<bool>) -> impl IntoElement {
    let show_left = move |tab: LeftToolTab| {
        let active = store::show_left_sidebar() && store::active_left_tab() == tab;
        let available = tab != LeftToolTab::Git || crate::plugins::vcs::commit_available();
        available && (active || store::stripe_tool_pinned(tab.i18n_key()))
    };
    let show_bottom = move |tab: BottomTab| {
        bottom_tab_available(tab)
            && (bottom_tab_active(tab) || store::stripe_tool_pinned(tab.i18n_key()))
    };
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
        .children(LeftToolTab::ALL.into_iter().map(move |tab| {
            let key = tab.i18n_key();
            let on_press: fn() = match tab {
                LeftToolTab::Git => crate::plugins::vcs::toggle,
                LeftToolTab::Project => || store::select_left_stripe_tab(LeftToolTab::Project),
                LeftToolTab::Resource => || store::select_left_stripe_tab(LeftToolTab::Resource),
                LeftToolTab::Structure => || store::select_left_stripe_tab(LeftToolTab::Structure),
                LeftToolTab::Search => || store::select_left_stripe_tab(LeftToolTab::Search),
                LeftToolTab::Cloud => || store::select_left_stripe_tab(LeftToolTab::Cloud),
            };
            when(
                move || show_left(tab),
                move || {
                    let btn = stripe_button(
                        focused,
                        tab.icon(),
                        move || tab.i18n_key(),
                        move || store::show_left_sidebar() && store::active_left_tab() == tab,
                        on_press,
                    );
                    with_context_menu(btn, stripe_context_menu(key, on_press))
                },
            )
        }))
        .child(more_tools_button())
        .child(view().flex_1().min_h(px(0.)))
        .children(
            [
                BottomTab::Reports,
                BottomTab::ApiChange,
                BottomTab::References,
                BottomTab::Tests,
                BottomTab::Todo,
                BottomTab::Inspector,
                BottomTab::Operation,
                BottomTab::Requestor,
                BottomTab::Profiler,
                BottomTab::Debug,
                BottomTab::BuildOutput,
                BottomTab::ScreenMirroring,
                BottomTab::HiLog,
                BottomTab::Terminal,
                BottomTab::CodeLinter,
                BottomTab::Problems,
                BottomTab::Git,
            ]
            .into_iter()
            .map(move |tab| {
                let key = tab.i18n_key();
                when(
                    move || show_bottom(tab),
                    move || {
                        if tab == BottomTab::Git {
                            let btn = stripe_button(
                                dock,
                                BottomTab::Git.icon(),
                                move || {
                                    if store::git::selected().is_some() {
                                        "vcs.git"
                                    } else {
                                        "vcs.open"
                                    }
                                },
                                crate::plugins::vcs::graph::visible,
                                crate::plugins::vcs::graph::toggle,
                            );
                            with_context_menu(
                                btn,
                                stripe_context_menu(key, crate::plugins::vcs::graph::toggle),
                            )
                            .into_element()
                        } else {
                            let btn = dock_button(dock, tab);
                            let open: fn() = match tab {
                                BottomTab::Operation => {
                                    || store::select_bottom_stripe_tab(BottomTab::Operation)
                                }
                                BottomTab::Requestor => {
                                    || store::select_bottom_stripe_tab(BottomTab::Requestor)
                                }
                                BottomTab::BuildOutput => {
                                    || store::select_bottom_stripe_tab(BottomTab::BuildOutput)
                                }
                                BottomTab::Problems => {
                                    || store::select_bottom_stripe_tab(BottomTab::Problems)
                                }
                                BottomTab::CodeLinter => {
                                    || store::select_bottom_stripe_tab(BottomTab::CodeLinter)
                                }
                                BottomTab::ScreenMirroring => {
                                    || store::select_bottom_stripe_tab(BottomTab::ScreenMirroring)
                                }
                                BottomTab::Inspector => {
                                    || store::select_bottom_stripe_tab(BottomTab::Inspector)
                                }
                                BottomTab::HiLog => {
                                    || store::select_bottom_stripe_tab(BottomTab::HiLog)
                                }
                                BottomTab::Profiler => {
                                    || store::select_bottom_stripe_tab(BottomTab::Profiler)
                                }
                                BottomTab::Debug => {
                                    || store::select_bottom_stripe_tab(BottomTab::Debug)
                                }
                                BottomTab::Terminal => {
                                    || store::select_bottom_stripe_tab(BottomTab::Terminal)
                                }
                                BottomTab::References => {
                                    || store::select_bottom_stripe_tab(BottomTab::References)
                                }
                                BottomTab::Todo => {
                                    || store::select_bottom_stripe_tab(BottomTab::Todo)
                                }
                                BottomTab::Reports => {
                                    || store::select_bottom_stripe_tab(BottomTab::Reports)
                                }
                                BottomTab::ApiChange => {
                                    || store::select_bottom_stripe_tab(BottomTab::ApiChange)
                                }
                                BottomTab::Tests => {
                                    || store::select_bottom_stripe_tab(BottomTab::Tests)
                                }
                                BottomTab::Git => crate::plugins::vcs::graph::toggle,
                            };
                            with_context_menu(btn, stripe_context_menu(key, open)).into_element()
                        }
                    },
                )
            }),
        )
}

fn stripe_context_menu(key: &'static str, toggle: fn()) -> Vec<AnyElement> {
    vec![
        context_menu_action(
            Some(Lucide::PanelLeft),
            tr("context.toggle_tool"),
            None,
            || false,
            toggle,
        )
        .into_element(),
        context_menu_action(
            Some(Lucide::Pin),
            move || -> SharedString {
                if store::stripe_tool_pinned(key) {
                    tr("stripe.unpin")()
                } else {
                    tr("stripe.pin")()
                }
            },
            None,
            || false,
            move || store::toggle_stripe_pin(key),
        )
        .into_element(),
        menu_divider().into_element(),
        context_menu_action(
            Some(Lucide::RotateCcw),
            tr("stripe.reset"),
            None,
            || false,
            store::reset_stripe_pins,
        )
        .into_element(),
    ]
}

fn dock_button(focused: Signal<bool>, tab: BottomTab) -> impl IntoElement {
    stripe_button(
        focused,
        tab.icon(),
        move || tab.i18n_key(),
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
            || store::active_bottom_tab() == BottomTab::ApiChange,
            crate::panels::migration::panel,
        ))
        .child(when(
            move || store::active_bottom_tab() == BottomTab::Problems,
            problems_panel,
        ))
        .child(when(
            move || store::active_bottom_tab() == BottomTab::CodeLinter,
            crate::panels::problems::linter::panel,
        ))
        .child(when(
            crate::windows::device::mirror_visible,
            crate::windows::device::mirror_panel,
        ))
        .child(when(
            move || store::active_bottom_tab() == BottomTab::HiLog,
            hilog_panel,
        ))
        .child(when(
            move || {
                store::show_bottom_panel() && store::active_bottom_tab() == BottomTab::Inspector
            },
            inspector_body,
        ))
        .child(when(
            move || store::active_bottom_tab() == BottomTab::Profiler,
            profiler_panel,
        ))
        .child(when(
            move || store::active_bottom_tab() == BottomTab::Operation,
            crate::panels::cloud::analyzer,
        ))
        .child(when(
            move || store::active_bottom_tab() == BottomTab::Requestor,
            crate::panels::cloud::requestor,
        ))
        .child(when(
            move || store::active_bottom_tab() == BottomTab::Debug,
            debug_panel,
        ))
        .child(when(
            move || store::active_bottom_tab() == BottomTab::Tests,
            crate::panels::testing::panel,
        ))
        .child(when(
            move || store::active_bottom_tab() == BottomTab::Todo,
            crate::panels::todo::todo_panel,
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

/// 右侧辅助栏。
fn right_auxiliary_panel() -> View {
    view().w_full().h_full().flex_col().child(
        when(
            || store::active_right_tab() == RightPanelTab::Previewer,
            || when(store::show_right_panel, previewer_body),
        )
        .otherwise(|| {
            when(
                || store::active_right_tab() == RightPanelTab::DeviceFiles,
                || {
                    when(
                        crate::windows::device::files_visible,
                        crate::windows::device::files_panel,
                    )
                },
            )
            .otherwise(|| {
                when(
                    || store::active_right_tab() == RightPanelTab::Database,
                    || when(store::show_right_panel, crate::panels::sandbox::panel),
                )
                .otherwise(|| {
                    when(
                        || store::active_right_tab() == RightPanelTab::Assistant,
                        crate::panels::assistant::panel,
                    )
                    .otherwise(|| {
                        when(
                            || {
                                store::active_right_tab() == RightPanelTab::Hierarchy
                                    && store::cpp::read(|s| s.graph.is_some())
                            },
                            crate::panels::cpp::panel,
                        )
                        .otherwise(|| {
                            when(
                                || store::active_right_tab() == RightPanelTab::Notifications,
                                crate::notices::timeline,
                            )
                            .otherwise(|| {
                                when(
                                    || store::active_right_tab() == RightPanelTab::Hvigor,
                                    crate::panels::hvigor::panel,
                                )
                                .otherwise(|| {
                                    when(
                                        || store::active_right_tab() == RightPanelTab::Kits,
                                        crate::panels::kit::panel,
                                    )
                                    .otherwise(auxiliary_tools)
                                })
                            })
                        })
                    })
                })
            })
        }),
    )
}

fn auxiliary_tools() -> View {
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
                    tool_title(
                        || store::active_right_tab().icon(),
                        || store::active_right_tab().label(),
                    )
                    .flex_1(),
                )
                .child(icon_button(
                    Lucide::Minus,
                    tr("explorer.hide_right_panel"),
                    || false,
                    store::toggle_right_panel,
                )),
        )
        .child(
            when(
                || store::active_right_tab() == RightPanelTab::Obfuscation,
                crate::windows::signing::rules_panel,
            )
            .otherwise(|| {
                scroll().flex_1().w_full().min_h(px(0.0)).child(
                    view()
                        .w_full()
                        .p_3()
                        .flex_col()
                        .child(when(
                            || store::active_right_tab() == RightPanelTab::AppAnalyzer,
                            crate::panels::quality::body,
                        ))
                        .child(when(
                            || store::active_right_tab() == RightPanelTab::Hierarchy,
                            crate::panels::source::hierarchy,
                        ))
                        .child(when(
                            || store::active_right_tab() == RightPanelTab::ApiReference,
                            crate::panels::source::api,
                        )),
                )
            }),
        )
}

fn right_tool_stripe(focused: Signal<bool>) -> impl IntoElement {
    let right = move |tab: RightPanelTab| {
        stripe_button(
            focused,
            tab.icon(),
            move || tab.i18n_key(),
            move || store::show_right_panel() && store::active_right_tab() == tab,
            move || store::select_right_stripe_tab(tab),
        )
    };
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
        .child(right(RightPanelTab::Notifications))
        .child(right(RightPanelTab::Assistant))
        .child(right(RightPanelTab::Kits))
        .child(right(RightPanelTab::DeviceFiles))
        .child(right(RightPanelTab::Database))
        .child(right(RightPanelTab::Hvigor))
        .child(right(RightPanelTab::Previewer))
        .child(right(RightPanelTab::AppAnalyzer))
        .child(right(RightPanelTab::Obfuscation))
        .child(right(RightPanelTab::Hierarchy))
        .child(right(RightPanelTab::ApiReference))
        .child(
            view()
                .w(px(20.0))
                .h(px(1.0))
                .my_1()
                .bg(move || theme().border),
        )
        .child(stripe_button(
            focused,
            Lucide::Smartphone,
            || "tabs.device",
            store::show_device_window,
            store::toggle_device_window,
        ))
        .child(stripe_button(
            focused,
            Lucide::Package,
            || "tabs.ohpm",
            store::show_ohpm_window,
            store::toggle_ohpm_window,
        ))
}

/// 文件路径固定在左下角，诊断与编辑器状态保持可见。
fn status_bar() -> impl IntoElement {
    view()
        .test_id("workspace-footer")
        .h(px(32.))
        .w_full()
        .flex_shrink_0()
        .child(crate::controls::viewport::horizontal(640., status_items()))
}

fn status_items() -> impl IntoElement {
    view()
        .h(px(32.0))
        .flex_shrink_0()
        .w_full()
        .min_w(px(0.0))
        .px_2p5()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .bg(move || theme().sidebar)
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
                    || store::git_branch().is_some(),
                    crate::plugins::vcs::status_menu,
                ))
                .child(breadcrumbs())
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
                        ),
                )
                .child(when(
                    move || store::sdk_notice().is_some(),
                    || {
                        nsh_base::button()
                            .on_press(store::open_sdk_manager)
                            .h(px(18.0))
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
                            .child(
                                text(move || store::sdk_notice().unwrap_or_default())
                                    .max_w(px(240.0))
                                    .truncate()
                                    .text_size(px(11.5))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || theme().foreground),
                            )
                    },
                ))
                .child(crate::plugins::command_menu("statusBar"))
                .child(when(
                    || store::build_busy() || store::devices_refreshing(),
                    || spinner_icon(14., || color(theme().ring)),
                ))
                .child(
                    view()
                        .max_w(relative(0.32))
                        .min_w(px(0.))
                        .overflow_hidden()
                        .tooltip(hint_tooltip(store::status_message))
                        .child(
                            text(store::status_message)
                                .test_id("workspace-status")
                                .w_full()
                                .truncate()
                                .text_size(px(11.5))
                                .line_height(LineHeight::Normal)
                                .text_color(move || theme().muted_foreground),
                        ),
                ),
        )
        .child(
            view()
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .gap_3()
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
                                .h(px(22.))
                                .rounded(px(3.))
                                .cursor_pointer()
                                .hover(|s| s.bg(|| theme().accent))
                                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                                .tooltip(hint_tooltip(tr("menu.language")))
                                .child(lucide_icon(Lucide::Globe, 12., || {
                                    color(theme().muted_foreground)
                                }))
                                .child(
                                    text(move || {
                                        SharedString::from(store::ui_language().short_code())
                                    })
                                    .text_size(px(12.)),
                                )
                                .child(lucide_icon(Lucide::ChevronDown, 11., || {
                                    color(theme().muted_foreground)
                                })),
                        )
                        .children(LanguageOption::ALL.into_iter().map(|lang| {
                            icon_menu_check_action(
                                move || store::ui_language() == lang,
                                lang.native_name(),
                                move || store::set_ui_language(lang),
                            )
                        })),
                )
                .child(crate::editor::status::controls()),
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
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1060.0), px(720.0));
        let mut app = Headless::start(config).expect("start sdk settings");
        app.wait_for("主菜单")?;
        app.press("主菜单")?;
        app.wait_for("文件")?;
        app.press("文件")?;
        app.press("SDK 管理...")?;
        app.wait_for("SDK 来源与安装目录")?;
        app.wait_for("SDK 根目录")?;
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
        app.press("Profiler")?;
        app.wait_for("采集 CPU")?;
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
            .child(status_bar())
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

    #[test]
    fn view_menu_resets_font_size_without_losing_soft_wrap() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<PresentationHarness>());
        config.environment.os = Os::MacOs;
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
            .child(status_bar())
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
            assert!(!app.screen().layout("id:toolbar.lint")?.unwrap().clipped);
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
        app.wait_for("同步")?;
        for width in [1160.0, 840.0, 1500.0, 840.0] {
            app.set_viewport(Size::new(px(width), px(560.0)))?;
            app.wait_for("主菜单")?;
            let header = app.screen().layout("id:workspace-toolbar")?.unwrap().bounds;
            assert!(header.size.height <= px(40.));
            let path = app.screen().layout("id:workspace-path")?.unwrap();
            assert!(path.bounds.origin.y >= px(528.) && !path.clipped);
            app.wait_for("active.ets")?;
            let mut right = px(0.0);
            for label in [
                "toolbar.sync",
                "toolbar.build",
                "toolbar.run",
                "toolbar.debug",
                "toolbar.lint",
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
        app.wait_for("选择多个设备…")?;
        app.wait_for("无线 / 远程连接设备…")?;
        app.wait_for("排查设备连接问题…")?;
        app.wait_for("设备管理器...")?;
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
        app.wait_for("Profiler")?;
        app.wait_for("终端")?;
        app.wait_for_gone("云开发", timeout)?;
        app.wait_for_gone("测试", timeout)?;

        app.press("id:stripe.more")?;
        app.wait_for("更多工具窗口")?;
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
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        crate::store::seed_sample_workspace_tree();
        workspace_shell()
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
}
