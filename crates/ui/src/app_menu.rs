//! One menu model feeds both the native menu and the in-window title bar.
//! Use NSH roles for editing and window commands so they follow keyboard focus.
use nsh_core::{
    desktop::MenuRole as Role,
    element::desktop::{MenuItem as Native, set_application_menu},
    platform::Os,
    prelude::*,
};

use crate::store::configurations as profiles;
use crate::{
    i18n::{tr, tr_string},
    plugins,
    store::{self, AppScreen, BottomTab, LeftToolTab, RightPanelTab, SplitDirection},
};
use open_deveco_core::BuildMode;

mod model;
pub(crate) use model::Item;
pub(crate) use model::{expanded_menu, main_menu};

pub(crate) fn distraction_free() -> bool {
    store::distraction_free()
}
fn toggle_distraction_free() {
    store::toggle_distraction_free();
}

pub(crate) fn view_mode_quick_menu_entries(prefix: &'static str) -> Vec<AnyElement> {
    let presentation_id = format!("{prefix}.presentation_mode");
    let distraction_id = format!("{prefix}.distraction_free");
    let toolbar_id = format!("{prefix}.toolbar");
    let bars_id = format!("{prefix}.tool_window_bars");
    let status_id = format!("{prefix}.status_bar");
    vec![
        crate::controls::icon_menu_check_action_with_shortcut(
            store::presentation_mode_active,
            || {
                if store::presentation_mode_active() {
                    tr("menu.exit_presentation_mode")()
                } else {
                    tr("menu.presentation_mode")()
                }
            },
            "",
            store::toggle_presentation_mode,
        )
        .test_id(&presentation_id)
        .into_element(),
        crate::controls::icon_menu_check_action_with_shortcut(
            distraction_free,
            || {
                if distraction_free() {
                    tr("menu.exit_distraction_free")()
                } else {
                    tr("menu.distraction_free")()
                }
            },
            "",
            toggle_distraction_free,
        )
        .disabled(store::presentation_mode_active)
        .test_id(&distraction_id)
        .into_element(),
        crate::controls::menu_divider().into_element(),
        crate::controls::icon_menu_check_action_with_shortcut(
            store::toolbar_visible,
            tr("menu.toolbar"),
            "",
            store::toggle_toolbar,
        )
        .disabled(store::distraction_free_layout)
        .test_id(&toolbar_id)
        .into_element(),
        crate::controls::icon_menu_check_action_with_shortcut(
            store::tool_window_bars_visible,
            tr("menu.tool_window_bars"),
            "",
            store::toggle_tool_window_bars,
        )
        .disabled(store::distraction_free_layout)
        .test_id(&bars_id)
        .into_element(),
        crate::controls::icon_menu_check_action_with_shortcut(
            store::status_bar_visible,
            tr("menu.status_bar"),
            "",
            store::toggle_status_bar,
        )
        .disabled(store::distraction_free_layout)
        .test_id(&status_id)
        .into_element(),
    ]
}

fn presentation_mode_item() -> Item {
    let key = if store::presentation_mode_active() {
        "menu.exit_presentation_mode"
    } else {
        "menu.presentation_mode"
    };
    let action = crate::workbench::action("appearance.presentation_mode");
    with_shortcut(
        command(tr_string(key)(), true, action.run),
        "appearance.presentation_mode",
    )
}

fn zen_mode_item() -> Item {
    let key = if store::zen_mode_active() {
        "menu.exit_zen_mode"
    } else {
        "menu.zen_mode"
    };
    let action = crate::workbench::action("appearance.zen_mode");
    with_shortcut(
        command(tr_string(key)(), true, action.run),
        "appearance.zen_mode",
    )
}

fn presentation_assistant_item() -> Item {
    let action = crate::workbench::action("appearance.presentation_assistant");
    with_shortcut(
        command(tr_string("menu.presentation_assistant")(), true, action.run)
            .checked(store::presentation_assistant_enabled()),
        "appearance.presentation_assistant",
    )
}

fn compact_mode_item() -> Item {
    let action = crate::workbench::action("appearance.compact_mode");
    with_shortcut(
        command(tr_string("menu.compact_mode")(), true, action.run).checked(store::compact_mode()),
        "appearance.compact_mode",
    )
}

fn power_save_item() -> Item {
    let action = crate::workbench::action("menu.power_save");
    with_shortcut(
        command(
            tr_string("menu.power_save")(),
            (action.enabled)(),
            action.run,
        )
        .checked(store::power_save_mode())
        .detail(tr_string("power_save.detail")())
        .keyed("menu.power_save"),
        "menu.power_save",
    )
}

// AppKit may still dispatch a disabled menu item through accessibility.
// Omit the callback as well as dimming the native item.
pub(crate) fn command(label: String, enabled: bool, run: impl Fn() + 'static) -> Item {
    let item = Item::new(label);
    if enabled && !crate::modals::is_open() {
        item.on_select(run)
    } else {
        item.disabled(true)
    }
}

fn with_shortcut(item: Item, key: &str) -> Item {
    if let Some(keys) = crate::workbench::shortcut(key) {
        item.shortcut(&keys, crate::workbench::editor_only(key))
    } else {
        item
    }
}

fn action_if(enabled: bool, key: &'static str, run: impl Fn() + 'static) -> Item {
    with_shortcut(
        command(tr_string(key)(), enabled, move || {
            run();
            crate::workspace::presentation_assistant::record_action(key);
        })
        .keyed(key),
        key,
    )
}

fn registered_action(id: &'static str) -> Item {
    let action = crate::workbench::action(id);
    with_shortcut(
        command(tr_string(id)(), (action.enabled)(), action.run).keyed(id),
        id,
    )
}

fn split_move_items() -> [Item; 2] {
    [
        registered_action("editor.split_move_right"),
        registered_action("editor.split_move_down"),
    ]
}

fn editor_maximize_item() -> Item {
    let action = crate::workbench::action("editor.maximize");
    let label = if store::editor_group_maximized() {
        "editor.normalize_splits"
    } else {
        "editor.maximize"
    };
    with_shortcut(
        command(tr_string(label)(), (action.enabled)(), action.run).keyed("editor.maximize"),
        "editor.maximize",
    )
}

fn active_tab_pin_item(enabled: bool) -> Item {
    let active = store::active_file_index();
    let label = if store::is_active_tab_pinned() {
        "tab_menu.unpin_tab"
    } else {
        "tab_menu.pin_tab"
    };
    command(tr_string(label)(), enabled && active.is_some(), move || {
        if let Some(index) = active {
            store::keep_tab(store::focused_group(), index);
            store::toggle_pin_tab(index);
        }
    })
    .keyed("tab_menu.pin_tab")
}

fn action(key: &'static str, run: impl Fn() + 'static) -> Item {
    action_if(true, key, run)
}

fn menu(key: &'static str, items: impl IntoIterator<Item = Item>) -> Item {
    Item::group(key, items)
}

fn survey_item() -> Item {
    let item = registered_action("maintenance.survey");
    if crate::maintenance::survey_available() {
        item
    } else {
        item.detail(tr_string("maintenance.survey_unavailable")())
    }
}

fn check_updates_item() -> Item {
    let item = registered_action("maintenance.check");
    if crate::maintenance::update_check_supported() {
        item
    } else {
        item.detail(tr_string("maintenance.check_unavailable")())
    }
}

fn export_diagnostics_item() -> Item {
    let item = registered_action("maintenance.export");
    if crate::maintenance::export_diagnostics_supported() {
        item
    } else {
        item.detail(tr_string("maintenance.export_unavailable")())
    }
}

fn application() -> Item {
    Item::submenu(
        "Open-DevEco",
        [
            registered_action("maintenance.about"),
            check_updates_item(),
            Item::separator(),
            action("menu.settings", store::open_preferences),
            Item::separator(),
            Item::role(Role::Hide),
            Item::role(Role::HideOthers),
            Item::role(Role::ShowAll),
            Item::separator(),
            Item::role(Role::Quit),
        ],
    )
}

fn file(workspace: bool, document: bool, native: bool) -> Item {
    let mut new = vec![
        action("menu.new_project", store::open_new_project_modal),
        action("welcome.clone_repo", store::open_clone_repo_modal),
    ];
    if !workspace {
        new.push(action("samples.title", crate::welcome::samples::open));
    }
    if workspace {
        new.push(Item::separator());
        use crate::windows::scaffold::{
            NewContext, NewMenuEntry, new_menu_entries, run_new_menu_entry,
        };
        fn convert(entry: NewMenuEntry, dir: Option<String>) -> Item {
            if entry.is_separator() {
                return Item::separator();
            }
            if entry.children.is_empty() {
                let target = dir;
                let label = entry.title().to_string();
                let item = entry;
                return command(label, true, move || {
                    run_new_menu_entry(&item, target.as_deref())
                });
            }
            let label = entry.title().to_string();
            Item::submenu(
                label,
                entry
                    .children
                    .into_iter()
                    .map(|child| convert(child, dir.clone())),
            )
        }
        let directory = store::scaffold::menu_directory();
        let context = NewContext::at(directory.as_deref());
        let target = || directory.clone();
        for entry in new_menu_entries(&context) {
            new.push(convert(entry, directory.clone()));
        }
        if context.cpp() {
            new.extend(store::cpp::CREATE.map(|(key, kind)| {
                let dir = target();
                action(key, move || store::cpp::new_file(kind, dir.as_deref()))
            }));
        }
        new.push(menu(
            "transfer.import",
            store::transfer::Mode::IMPORTS.into_iter().map(|mode| {
                let dir = target();
                action(mode.key(), move || {
                    store::transfer::open(mode, dir.as_deref())
                })
            }),
        ));
        new.push(Item::separator());
        for (key, is_dir) in [("explorer.new_file", false), ("explorer.new_folder", true)] {
            let dir = target().unwrap_or_default();
            new.push(action(key, move || {
                store::begin_new_entry(dir.clone(), is_dir)
            }));
        }
        new.push(action("explorer.new_scratch", store::scratch::open_create));
    }
    let mut items = vec![
        menu("menu.new", new),
        action("menu.open_project", store::open_project_dialog),
    ];
    if workspace {
        items.extend([
            action("samples.title", crate::welcome::samples::open),
            action("menu.sdk_manager", store::open_sdk_settings),
            action("menu.settings", store::open_preferences),
        ]);
        items.extend(
            store::transfer::Mode::ACTIONS
                .into_iter()
                .map(|mode| action(mode.key(), move || store::transfer::open(mode, None))),
        );
    }
    let recent = store::other_recent_projects();
    if !recent.is_empty() {
        items.push(menu(
            "menu.recent",
            recent.into_iter().map(|project| {
                command(project.path.to_string(), true, move || {
                    store::open_recent_project(&project.path)
                })
            }),
        ));
    }
    if workspace {
        items.extend([
            action("vcs.attach", store::attach_folders),
            menu(
                "tab_menu.local_history",
                [
                    action("tab_menu.show_local_history", || {
                        store::open_selected_history(false)
                    }),
                    action("tab_menu.put_label", || store::open_selected_history(true)),
                ],
            ),
            action("signing.structure", crate::windows::signing::open_structure),
            Item::separator(),
            action_if(
                document || crate::editor::compare::can_save(),
                "menu.save_file",
                crate::editor::compare::save_active_or_source,
            ),
            action_if(
                document || (workspace && crate::editor::covered_active()),
                "editor.close_tab",
                store::close_active_tab,
            ),
            registered_action("editor.reopen_tab"),
            action("menu.reload_all", store::reload_all_from_disk),
            action_if(!store::build_busy(), "build_sync.sync", store::trigger_sync),
            menu(
                "menu.manage_settings",
                [
                    action("settings_io.import", crate::maintenance::import_settings),
                    action("settings_io.export", crate::maintenance::export_settings),
                    action("settings_io.restore", crate::maintenance::restore_settings),
                ],
            ),
            action("menu.invalidate_caches", store::invalidate_caches),
            action("menu.back_welcome", store::back_to_welcome),
        ]);
    }
    items.extend([Item::separator(), power_save_item()]);
    if !native && matches!(nsh_core::element::os(), Os::Windows | Os::Linux) {
        items.extend([Item::separator(), Item::role(Role::Quit)]);
    }
    menu("menu.file", items)
}

fn edit(workspace: bool) -> Item {
    let mut items = vec![
        Item::role(Role::Undo),
        Item::role(Role::Redo),
        Item::separator(),
        Item::role(Role::Cut),
        Item::role(Role::Copy),
        Item::role(Role::Paste),
        Item::separator(),
        Item::role(Role::SelectAll),
    ];
    if workspace {
        items.extend([
            Item::separator(),
            registered_action("editing.expand"),
            registered_action("editing.shrink"),
            registered_action("navigation.next_match"),
            Item::separator(),
            registered_action("editing.join"),
            registered_action("editing.duplicate"),
            registered_action("editing.duplicate_up"),
            registered_action("editing.delete"),
            Item::separator(),
            registered_action("editing.add_caret_above"),
            registered_action("editing.add_caret_below"),
            registered_action("editing.select_all_occurrences"),
            registered_action("editing.select_previous_occurrence"),
            registered_action("editing.split_selection"),
            Item::separator(),
            registered_action("editing.toggle_case"),
            registered_action("editing.uppercase"),
            registered_action("editing.lowercase"),
            registered_action("editing.title_case"),
            registered_action("editing.sort_ascending"),
            registered_action("editing.sort_descending"),
            registered_action("editing.trim_whitespace"),
            Item::separator(),
            registered_action("editing.match_bracket"),
            registered_action("editing.code_block_start"),
            registered_action("editing.code_block_end"),
            registered_action("editing.subword_left"),
            registered_action("editing.subword_right"),
            Item::separator(),
            action("lookup.find", || crate::editor::find::open(false)),
            action("lookup.replace", || crate::editor::find::open(true)),
            action("menu.find_in_files", crate::workspace::find_in_files),
            action("lookup.files", crate::workspace::replace_in_files),
            Item::separator(),
            registered_action("menu.column_selection").checked(store::column_selection_mode()),
            menu(
                "menu.bookmarks",
                [
                    action("navigation.mark", store::navigation::toggle_bookmark),
                    action(
                        "navigation.mark_mnemonic",
                        store::navigation::open_mnemonic_modal,
                    ),
                    action_if(
                        store::navigation::has_marks(),
                        "navigation.next",
                        store::navigation::next_bookmark,
                    ),
                    action_if(
                        store::navigation::has_marks(),
                        "navigation.previous",
                        store::navigation::previous_bookmark,
                    ),
                ],
            ),
            action_if(
                store::active_file_index().is_some(),
                "menu.references",
                store::find_references_at_cursor,
            ),
            menu(
                "compare.title",
                [
                    action(
                        "compare.files",
                        crate::editor::compare::compare_two_files_dialog,
                    ),
                    action(
                        "compare.directories",
                        crate::editor::compare::compare_directories_dialog,
                    ),
                    action_if(
                        store::active_file_index().is_some(),
                        "compare.with_clipboard",
                        || {
                            if let Some((path, _)) = store::active_file_snapshot() {
                                crate::editor::compare::compare_with_clipboard(path);
                            }
                        },
                    ),
                ],
            ),
        ]);
    }
    menu("menu.edit", items)
}

fn zoom_menu() -> Item {
    use crate::theme::display;
    let mut items = vec![
        registered_action("appearance.zoom_in"),
        registered_action("appearance.zoom_out"),
        registered_action("appearance.zoom_reset"),
        Item::separator(),
    ];
    let current = display::zoom();
    items.extend(display::ZOOM_LEVELS.map(|percent| {
        command(format!("{percent}%"), percent != current, move || {
            display::set_zoom(percent)
        })
        .checked(percent == current)
        .radio()
    }));
    menu("customize.zoom", items)
}

fn view_menu(document: bool) -> Item {
    let mut items = vec![action("tabs.project", || {
        store::select_left_stripe_tab(LeftToolTab::Project)
    })];
    for tab in [
        LeftToolTab::Bookmarks,
        LeftToolTab::Structure,
        LeftToolTab::ProgrammingAgent,
        LeftToolTab::Cloud,
        LeftToolTab::Resource,
        LeftToolTab::Search,
        LeftToolTab::OhpmIndex,
    ] {
        items.push(action(tab.i18n_key(), move || {
            store::select_left_stripe_tab(tab)
        }));
    }
    items.push(registered_action("vcs.commit_tab"));
    items.push(Item::separator());
    for tab in [
        BottomTab::BuildOutput,
        BottomTab::Run,
        BottomTab::Debug,
        BottomTab::Tests,
        BottomTab::ScreenMirroring,
        BottomTab::HiLog,
        BottomTab::PreviewerLog,
        BottomTab::Inspector,
        BottomTab::Profiler,
        BottomTab::SimulatorProfiler,
        BottomTab::Operation,
        BottomTab::Requestor,
        BottomTab::Problems,
        BottomTab::CodeLinter,
        BottomTab::CodeScanner,
        BottomTab::References,
        BottomTab::Todo,
        BottomTab::UiGeneration,
    ] {
        items.push(action(tab.i18n_key(), move || {
            store::select_bottom_stripe_tab(tab)
        }));
    }
    items.push(action("migration.title", store::migration::open));
    items.push(action(
        "migration.migrate_title",
        store::migration::open_migrate,
    ));
    items.push(action("tabs.terminal", || {
        store::select_bottom_stripe_tab(BottomTab::Terminal)
    }));
    items.push(action_if(
        store::git::selected().is_some(),
        "vcs.open",
        plugins::vcs::graph::toggle,
    ));
    items.push(Item::separator());
    for tab in [
        RightPanelTab::Notifications,
        RightPanelTab::Assistant,
        RightPanelTab::ApplicationAgent,
        RightPanelTab::QuickStart,
        RightPanelTab::Kits,
        RightPanelTab::Database,
        RightPanelTab::Hvigor,
        RightPanelTab::DeviceFiles,
        RightPanelTab::Previewer,
        RightPanelTab::GraphicsProfiler,
        RightPanelTab::Simulator,
        RightPanelTab::AppAnalyzer,
        RightPanelTab::Obfuscation,
        RightPanelTab::Hierarchy,
        RightPanelTab::IncludeHierarchy,
        RightPanelTab::ApiReference,
    ] {
        items.push(action(tab.i18n_key(), move || {
            if tab == RightPanelTab::ApiReference {
                store::source::reference::open_tool_window();
                return;
            }
            store::select_right_stripe_tab(tab);
            if tab == RightPanelTab::QuickStart && tab.visible() {
                crate::workspace::quick_start::focus_panel();
            }
        }));
    }
    items.push(action("kit.partner", store::kit::open_partners));
    items.push(action("testing.coverage", store::open_coverage_report));
    items.push(action("services.title", || {
        store::select_bottom_stripe_tab(BottomTab::Services)
    }));
    use crate::store::breadcrumbs::{self, Position};
    let mut positions: Vec<_> = [
        (Position::Top, "menu.nav_top"),
        (Position::Bottom, "menu.nav_bottom"),
        (Position::Hidden, "menu.nav_hidden"),
    ]
    .into_iter()
    .map(|(pos, key)| {
        action(key, move || breadcrumbs::set_position(pos))
            .checked(pos == breadcrumbs::position())
            .radio()
    })
    .collect();
    positions.push(Item::separator());
    positions.push(
        action("menu.nav_members", || {
            breadcrumbs::set_members(!breadcrumbs::members())
        })
        .checked(breadcrumbs::members()),
    );
    let mut entries = vec![
        menu("menu.tool_windows", items),
        menu(
            "menu.appearance",
            [
                presentation_mode_item(),
                action_if(
                    !store::presentation_mode_active() && !store::zen_mode_active(),
                    if distraction_free() {
                        "menu.exit_distraction_free"
                    } else {
                        "menu.distraction_free"
                    },
                    toggle_distraction_free,
                ),
                zen_mode_item(),
                compact_mode_item(),
                presentation_assistant_item(),
                Item::role(Role::ToggleFullScreen),
                zoom_menu(),
                registered_action("appearance.ui_font"),
                Item::separator(),
                registered_action("menu.toolbar").checked(store::toolbar_visible()),
                registered_action("menu.tool_window_bars")
                    .checked(store::tool_window_bars_visible()),
                registered_action("menu.status_bar").checked(store::status_bar_visible()),
                menu("navigation.bar", positions),
            ],
        ),
    ];
    if crate::editor::editing::available() {
        entries.push(menu(
            "menu.active_editor",
            [
                registered_action("editor.soft_wrap")
                    .checked(store::presentation_controls().wrapped),
                Item::separator(),
                registered_action("editor.toggle_whitespaces")
                    .checked(store::editor_pref(|p| p.editor_options.general.whitespaces)),
                registered_action("editor.toggle_indent_guides").checked(store::editor_pref(|p| {
                    p.editor_options.general.indent_guides
                })),
                registered_action("editor.toggle_active_line")
                    .checked(store::editor_pref(|p| p.editor_options.general.active_line)),
                registered_action("editor.toggle_line_numbers").checked(store::editor_pref(|p| {
                    p.editor_options.general.line_numbers
                })),
                registered_action("editor.toggle_rulers")
                    .checked(store::editor_pref(|p| p.editor_options.general.rulers)),
                registered_action("editor.toggle_sticky_lines")
                    .checked(store::sticky_lines_enabled()),
                registered_action("editor.toggle_scroll_beyond").checked(store::editor_pref(|p| {
                    p.editor_options.general.scroll_beyond_last_line
                })),
                registered_action("editor.toggle_ligatures")
                    .checked(store::editor_pref(|p| p.ligatures)),
                Item::separator(),
                registered_action("editor.increase_font_size"),
                registered_action("editor.decrease_font_size"),
                registered_action("editor.reset_font_size"),
                Item::separator(),
                editor_maximize_item(),
                active_tab_pin_item(document),
            ],
        ));
    }
    entries.extend([
        action("explorer.refresh", store::refresh_workspace_tree),
        action("menu.toggle_explorer", store::toggle_left_sidebar),
        action("menu.open_previewer", store::trigger_preview),
        action("menu.open_profiler", store::trigger_profiler),
        action("menu.toggle_bottom_panel", store::toggle_bottom_panel),
        action("menu.toggle_right_panel", store::toggle_right_panel),
        Item::separator(),
        action(
            "navigation.recent_files",
            store::navigation::open_recent_files,
        ),
        action(
            "navigation.recent_changed_files",
            store::navigation::open_recent_changed_files,
        ),
        action(
            "navigation.recent_locations",
            store::navigation::open_recent_locations,
        ),
    ]);
    menu("menu.view", entries)
}

fn build_menu(busy: bool) -> Item {
    let mut items = vec![
        action_if(!busy, "menu.build_target", store::trigger_build),
        action_if(!busy, "menu.sync_project", store::trigger_sync),
        menu(
            "run_config.build_as",
            store::arkui_x::targets().into_iter().map(|target| {
                command(store::arkui_x::label(target), !busy, move || {
                    store::build_as(target)
                })
            }),
        ),
        Item::separator(),
        action_if(
            !busy,
            "signing.wizard",
            crate::windows::signing::open_wizard,
        ),
        action_if(
            !busy,
            "release.title",
            crate::windows::signing::open_release,
        ),
        action_if(
            !busy,
            "signing.upload",
            crate::windows::signing::open_upload,
        ),
        Item::separator(),
        action_if(!busy, "run_config.clean", store::clean),
        action_if(!busy, "run_config.rebuild", store::rebuild),
        Item::separator(),
        action("analysis.build", store::analysis::show),
        action("analysis.package", store::analysis::choose_package),
        Item::separator(),
        action("run_config.debug", || profiles::set_mode(BuildMode::Debug))
            .checked(profiles::mode() == BuildMode::Debug)
            .radio(),
        action("run_config.release", || {
            profiles::set_mode(BuildMode::Release)
        })
        .checked(profiles::mode() == BuildMode::Release)
        .radio(),
        command(
            profiles::sign_action().to_string(),
            true,
            profiles::toggle_sign,
        ),
        action("run_config.edit", profiles::open),
        action_if(
            store::can_cancel(),
            "panels.build_cancel",
            store::cancel_active_build,
        ),
    ];
    let projects = store::native::projects();
    if !projects.is_empty() {
        items.push(Item::separator());
    }
    for project in projects {
        let mut entries: Vec<_> = project
            .actions()
            .map(|(action, key)| {
                let target = project.clone();
                action_if(!busy, key, move || store::native::start(&target, action))
            })
            .collect();
        if project.language == open_deveco_core::LanguageId::Cpp {
            let target = project.clone();
            entries.insert(
                0,
                action_if(!busy, "cpp.refresh", move || {
                    store::native::refresh(&target)
                }),
            );
        }
        items.push(Item::submenu(project.label.to_string(), entries));
    }
    menu("menu.build", items)
}

fn source_floating_item(
    enabled: bool,
    key: &'static str,
    run: impl Fn() + 'static,
) -> crate::controls::FloatingMenuItem {
    let label: SharedString = tr_string(key)().into();
    let shortcut = crate::controls::command_shortcut_label(key);
    crate::controls::FloatingMenuItem::action(
        None,
        label,
        (!shortcut.is_empty()).then_some(shortcut),
        !enabled,
        run,
    )
}

pub(crate) fn source_floating_actions(
    generate: bool,
    available: bool,
) -> Vec<crate::controls::FloatingMenuItem> {
    use store::source::{GENERATE, REFACTOR, can_undo, move_active, picker, start, undo};
    let commands = if generate { GENERATE } else { REFACTOR };
    let mut items: Vec<_> = commands
        .iter()
        .map(|&(action, key, _)| source_floating_item(available, key, move || start(action)))
        .collect();
    if !generate {
        items.insert(
            0,
            source_floating_item(available, "source.this", || picker(false)),
        );
        items.push(source_floating_item(available, "source.move", move_active));
        items.push(source_floating_item(can_undo(), "source.undo", undo));
    }
    items
}

pub(crate) fn navigation_floating_actions(
    document: bool,
) -> Vec<crate::controls::FloatingMenuItem> {
    use store::source::navigation::*;
    let mut items: Vec<_> = NAVIGATION
        .iter()
        .map(|&(key, op)| source_floating_item(document, key, move || go(op)))
        .collect();
    items.push(source_floating_item(
        document,
        "source.show_api",
        store::source::reference::open_selection,
    ));
    items
}

fn source_actions(generate: bool, available: bool) -> Vec<Item> {
    use store::source::{GENERATE, REFACTOR, can_undo, move_active, picker, start, undo};
    let commands = if generate { GENERATE } else { REFACTOR };
    let mut items: Vec<_> = commands
        .iter()
        .map(|&(action, key, _)| action_if(available, key, move || start(action)))
        .collect();
    if !generate {
        items.insert(0, action_if(available, "source.this", || picker(false)));
        items.push(action_if(available, "source.move", move_active));
        items.push(action_if(can_undo(), "source.undo", undo));
    }
    items
}
fn navigation_actions(document: bool) -> Vec<Item> {
    use store::source::navigation::*;
    let mut items: Vec<_> = NAVIGATION
        .iter()
        .map(|&(key, op)| action_if(document, key, move || go(op)))
        .collect();
    items.push(action_if(
        document,
        "source.show_api",
        store::source::reference::open_selection,
    ));
    items
}
fn workspace_menus(document: bool, can_rename: bool, busy: bool, refactor: bool) -> [Item; 6] {
    let mut refactorings = vec![
        action_if(
            document,
            "modals.rename_symbol_title",
            store::begin_rename_symbol_at_cursor,
        ),
        action_if(document && can_rename, "tab_menu.rename_file", || {
            if let Some(idx) = store::active_file_index() {
                store::begin_rename_tab(idx);
            }
        }),
    ];
    refactorings.extend(source_actions(
        false,
        document && store::source::available(),
    ));
    if store::cpp::is_cpp() {
        refactorings.extend(store::cpp::REFACTORS.into_iter().map(|kind| {
            action(store::cpp::refactor_key(kind), move || {
                store::cpp::refactor(kind)
            })
        }));
    }
    if refactor {
        refactorings.push(action("refactor.open", store::refactor::open));
    }
    if store::can_undo_plugin_workspace_edit() {
        refactorings.push(action("plugin_tools.undo", || {
            store::request_undo_plugin_workspace_edit();
        }));
    }
    if store::can_redo_plugin_workspace_edit() {
        refactorings.push(action("refactor.redo", || {
            store::redo_plugin_workspace_edit();
        }));
    }
    let run_item = |key, run: fn()| {
        with_shortcut(
            command(
                store::run_action_label(key).to_string(),
                !busy && !store::run_output::stopping() && store::arkui_x::allows_run(),
                run,
            ),
            key,
        )
    };
    let debug_item = {
        let item = with_shortcut(
            command(
                store::run_action_label("toolbar.debug").to_string(),
                profiles::can_debug_active(),
                store::trigger_debug,
            ),
            "toolbar.debug",
        );
        if let Some(reason) = profiles::active_debug_disabled_reason() {
            item.detail(tr_string(reason)())
        } else {
            item
        }
    };
    let goto = crate::workbench::action("navigation.goto");
    let line_column = (goto.enabled)().then(|| {
        with_shortcut(
            command(tr_string("navigation.goto_menu")(), true, goto.run),
            goto.id,
        )
    });
    [
        view_menu(document),
        menu(
            "menu.navigate",
            [
                registered_action("navigation.bar"),
                action_if(
                    store::navigation::can_back(),
                    "navigation.back",
                    store::navigation::back,
                ),
                action_if(
                    store::navigation::can_forward(),
                    "navigation.forward",
                    store::navigation::forward,
                ),
            ]
            .into_iter()
            .chain(line_column)
            .chain([
                registered_action("navigation.next_error"),
                registered_action("navigation.previous_error"),
                action_if(store::cpp::is_cpp(), "cpp.switch", store::cpp::switch),
                action_if(store::cpp::is_cpp(), "cpp.import", store::cpp::hierarchy),
                action_if(
                    document,
                    "navigation.mark",
                    store::navigation::toggle_bookmark,
                ),
                action_if(
                    document,
                    "navigation.mark_mnemonic",
                    store::navigation::open_mnemonic_modal,
                ),
                action_if(
                    store::navigation::has_marks(),
                    "navigation.next",
                    store::navigation::next_bookmark,
                ),
                action_if(
                    store::navigation::has_marks(),
                    "navigation.previous",
                    store::navigation::previous_bookmark,
                ),
                action(
                    "navigation.recent_files",
                    store::navigation::open_recent_files,
                ),
                action(
                    "navigation.recent_changed_files",
                    store::navigation::open_recent_changed_files,
                ),
                action(
                    "navigation.recent_locations",
                    store::navigation::open_recent_locations,
                ),
                registered_action("menu.last_edit"),
                registered_action("menu.next_edit"),
                registered_action("menu.file_structure"),
                action_if(document, "source.implementation", || {
                    store::source::navigation::go(
                        store::source::navigation::Navigate::Implementation,
                    )
                }),
                action_if(document, "source.type", || {
                    store::source::navigation::go(store::source::navigation::Navigate::Type)
                }),
                menu("source.hierarchy", navigation_actions(document)),
                action("workbench.goto_class", plugins::open_search_classes),
                action("workbench.goto_file", plugins::open_search_files),
                action(
                    "modals.workspace_symbol_title",
                    store::open_workspace_symbol_modal,
                ),
                action("workbench.goto_text", plugins::open_search_text),
                action("workbench.everywhere", plugins::open_everywhere),
                registered_action("workbench.commands"),
                action_if(
                    document,
                    "workbench.definition",
                    crate::workbench::definition,
                ),
                registered_action("source.quick_doc"),
                registered_action("source.quick_def"),
                action_if(
                    store::lite_companion().is_some(),
                    "workbench.lite_companion",
                    store::open_lite_companion,
                ),
                action_if(document, "explorer.locate_file", store::locate_active_file),
                action_if(
                    document,
                    "menu.references",
                    store::find_references_at_cursor,
                ),
            ]),
        ),
        menu(
            "menu.code",
            [
                registered_action("editing.complete"),
                registered_action("editing.complete_statement"),
                registered_action("editing.insert_live_template"),
                registered_action("editing.surround_live_template"),
                registered_action("editing.inline_ai"),
                registered_action("ai.inline_question"),
                registered_action("editing.line_comment"),
                registered_action("editing.block_comment"),
                registered_action("editing.move_down"),
                registered_action("editing.move_up"),
                menu(
                    "menu.fold",
                    [
                        registered_action("editing.fold"),
                        registered_action("editing.unfold"),
                        registered_action("editing.fold_recursive"),
                        registered_action("editing.unfold_recursive"),
                        Item::separator(),
                        registered_action("editing.fold_all"),
                        registered_action("editing.unfold_all"),
                        Item::separator(),
                        registered_action("editing.fold_selection"),
                        Item::separator(),
                        registered_action("editing.fold_doc_comments"),
                        registered_action("editing.unfold_doc_comments"),
                        Item::separator(),
                        registered_action("editing.fold_level_1"),
                        registered_action("editing.fold_level_2"),
                        registered_action("editing.fold_level_3"),
                        registered_action("editing.fold_level_4"),
                        registered_action("editing.fold_level_5"),
                        Item::separator(),
                        registered_action("editing.expand_level_1"),
                        registered_action("editing.expand_level_2"),
                        registered_action("editing.expand_level_3"),
                        registered_action("editing.expand_level_4"),
                        registered_action("editing.expand_level_5"),
                    ],
                ),
                Item::separator(),
                menu(
                    "codescanner.title",
                    [
                        action(
                            "codescanner.config",
                            crate::panels::codescanner::open_config,
                        ),
                        action("codescanner.scan", crate::panels::codescanner::scan),
                    ],
                ),
                menu(
                    "inspection.linter",
                    [
                        action("inspection.full", store::inspection::linter::full),
                        action_if(
                            store::inspection::linter::git_available(),
                            "inspection.incremental",
                            store::inspection::linter::incremental,
                        ),
                        action("inspection.generate", store::inspection::linter::generate),
                        Item::separator(),
                        action("inspection.import", store::inspection::linter::import),
                    ],
                ),
                if store::cpp::is_cpp() {
                    menu(
                        "cpp.generate",
                        store::cpp::ACTIONS.map(|kind| {
                            action(store::cpp::generate_key(kind), move || {
                                store::cpp::generate(kind)
                            })
                        }),
                    )
                } else {
                    menu(
                        "source.generate",
                        source_actions(true, document && store::source::available()),
                    )
                },
                registered_action("refactor_tools.override"),
                registered_action("refactor_tools.surround"),
                action_if(store::cpp::cmake(), "cpp.insert", store::cpp::insert),
                action_if(document, "menu.code_format", store::format_active_file),
                registered_action("menu.reformat_file"),
                action_if(document, "reformat.rearrange_entries", || {
                    store::reformat_file(
                        open_deveco_core::SaveActions::default(),
                        store::ReformatScope::WholeFile,
                        None,
                        true,
                    );
                }),
                action_if(document, "reformat.code_cleanup", || {
                    store::reformat_file(
                        open_deveco_core::SaveActions {
                            cleanup: true,
                            ..Default::default()
                        },
                        store::ReformatScope::WholeFile,
                        None,
                        false,
                    );
                }),
                action_if(document, "vision.optimize", store::optimize_imports),
                action_if(document, "menu.code_lint", store::trigger_lint),
                action("inspection.inspect", store::inspection::start),
                action_if(document, "inspection.fix", store::inspection::fix_current),
                action_if(
                    store::testing::can_generate(),
                    "testing.create_local",
                    || {
                        store::testing::generate_current(
                            open_deveco_core::TestKind::LocalTest,
                            false,
                        )
                    },
                ),
                action_if(
                    store::testing::can_generate(),
                    "testing.create_instrument",
                    || {
                        store::testing::generate_current(
                            open_deveco_core::TestKind::OhosInstrumentTest,
                            false,
                        )
                    },
                ),
                action_if(
                    store::testing::can_generate(),
                    "testing.create_ui",
                    store::testing::create_ui_current,
                ),
                action_if(
                    store::testing::can_generate(),
                    "testing.create_mock",
                    || {
                        store::testing::generate_current(
                            open_deveco_core::TestKind::LocalTest,
                            true,
                        )
                    },
                ),
                action_if(
                    document,
                    "modals.code_actions_title",
                    store::request_code_actions_at_cursor,
                ),
                Item::separator(),
                action("menu.analyze_stack_trace", || {
                    crate::panels::faultlog::open_stack_trace()
                }),
            ],
        ),
        menu("menu.refactor", refactorings),
        build_menu(busy),
        menu(
            "menu.run",
            [
                run_item("toolbar.run", store::trigger_run),
                action_if(
                    !busy && !store::run_output::stopping() && !store::debug_active(),
                    "debugger.launch",
                    crate::windows::launch::open,
                ),
                debug_item,
                registered_action("run_tabs.rerun"),
                running_list(),
                action_if(
                    store::tasks::has_cancellable(),
                    "tasks.cancel_all",
                    store::tasks::cancel_all,
                ),
                action("testing.history_title", || {
                    store::select_bottom_stripe_tab(BottomTab::Tests);
                }),
                menu(
                    "debugger.actions",
                    [
                        action_if(
                            store::can_resume(),
                            "panels.debug_step_over",
                            store::debug_step_over,
                        ),
                        action_if(
                            store::can_resume(),
                            "panels.debug_step_into",
                            store::debug_step_into,
                        ),
                        registered_action("run_tabs.force_step"),
                        action_if(store::can_smart_step(), "debugger.smart", store::smart_step),
                        action_if(
                            store::can_resume(),
                            "panels.debug_step_out",
                            store::debug_step_out,
                        ),
                        action_if(store::can_resume(), "debugger.cursor", store::run_to_cursor),
                        action_if(
                            store::can_resume(),
                            "debugger.force_cursor",
                            store::force_to_cursor,
                        ),
                        registered_action("debugger.restart"),
                        registered_action("debugger.resume"),
                        registered_action("debugger.evaluate"),
                        action_if(store::can_pause(), "panels.debug_pause", store::debug_pause),
                    ]
                    .into_iter()
                    .chain(
                        store::can_jump().then(|| action("debugger.goto", store::jump_to_cursor)),
                    ),
                ),
                menu(
                    "debugger.toggle_point",
                    [
                        action_if(
                            document,
                            "debugger.line",
                            crate::windows::breakpoints::toggle,
                        ),
                        action_if(
                            document,
                            "debugger.toggle",
                            crate::windows::breakpoints::toggle_enabled,
                        ),
                    ],
                ),
                action_if(
                    !store::testing::running(),
                    "testing.configure",
                    crate::windows::test_configuration::open,
                ),
                action_if(
                    store::testing::can_run(),
                    "testing.run_all",
                    store::testing::run_all,
                ),
                action_if(
                    store::testing::can_rerun(),
                    "testing.rerun",
                    store::testing::rerun_failed,
                ),
                action_if(
                    store::testing::can_cover(),
                    "testing.local_coverage",
                    store::testing::run_coverage,
                ),
                action_if(
                    !busy && !store::debug_active(),
                    "attach.menu",
                    crate::windows::attach::open,
                ),
                action_if(
                    !busy && !store::debug_active(),
                    "debugger.dump",
                    crate::windows::debug_targets::core,
                ),
                action("debugger.multiple", crate::windows::debug_targets::devices),
                action("debugger.view", crate::windows::breakpoints::open),
                registered_action("run_tabs.mute").checked(store::breakpoints_muted()),
                action_if(store::can_reload(), "debugger.apply", store::apply_changes),
                action_if(
                    store::can_stop_debugging(),
                    "panels.debug_stop",
                    store::stop_debugging,
                ),
                action("run_config.edit", profiles::open),
                action_if(
                    store::run_output::can_stop(),
                    "run_output.stop",
                    store::run_output::stop,
                ),
            ],
        ),
    ]
}

fn running_ids() -> (Vec<u64>, Vec<u64>) {
    let runs = store::run_output::tabs()
        .into_iter()
        .filter(|&id| store::run_output::live(id))
        .collect();
    let debug = store::debug_sessions::tabs()
        .into_iter()
        .filter(|&id| store::debug_sessions::live(id))
        .collect();
    (runs, debug)
}

fn running_list() -> Item {
    let (runs, debug) = running_ids();
    let mut items = Vec::new();
    for id in runs {
        let label = format!(
            "{} · {}",
            nsh_core::t!("tabs.run"),
            store::run_output::label(id)
        );
        items.push(
            command(label, true, move || {
                if store::run_output::live(id) {
                    store::run_output::select(id);
                    if !BottomTab::Run.visible() {
                        store::select_bottom_stripe_tab(BottomTab::Run);
                    }
                }
            })
            .checked(store::run_output::selected() == Some(id))
            .radio(),
        );
    }
    for id in debug {
        let label = format!(
            "{} · {}",
            nsh_core::t!("tabs.debug"),
            store::debug_sessions::label(id)
        );
        items.push(
            command(label, !store::build_busy(), move || {
                if store::debug_sessions::live(id) {
                    store::debug_sessions::select(id);
                    if !BottomTab::Debug.visible() {
                        store::select_bottom_stripe_tab(BottomTab::Debug);
                    }
                }
            })
            .checked(store::debug_sessions::selected() == Some(id))
            .radio(),
        );
    }
    menu("run_tabs.list", items)
}

fn view_debugging_menu() -> Item {
    let available = store::view_debugging::available_target().is_some();
    let boundary = action_if(
        available,
        "view_debugging.show_view_boundary",
        store::view_debugging::toggle_view_boundary,
    )
    .checked(store::view_debugging::view_boundary_active())
    .detail(store::view_debugging::view_boundary_detail());
    let updates = action_if(
        available,
        "view_debugging.show_view_updates",
        store::view_debugging::toggle_view_updates,
    )
    .checked(store::view_debugging::view_updates_active())
    .detail(store::view_debugging::view_updates_detail());
    let color_cache = action_if(
        available,
        "view_debugging.color_cache",
        store::view_debugging::toggle_color_cache,
    )
    .checked(store::view_debugging::color_cache_active())
    .detail(store::view_debugging::color_cache_detail());
    let overdraw = action_if(
        available,
        "view_debugging.overdraw",
        store::view_debugging::toggle_overdraw,
    )
    .checked(store::view_debugging::overdraw_active())
    .detail(store::view_debugging::menu_detail());
    menu(
        "view_debugging.title",
        [boundary, updates, color_cache, overdraw],
    )
}

fn layouts_menu(entries: store::layouts::Entries) -> Item {
    let mut items = vec![
        registered_action("layouts.default")
            .checked(entries.active == Some(0))
            .radio(),
    ];
    if !entries.names.is_empty() {
        items.push(Item::separator());
    }
    for (id, name) in entries.names {
        let active = entries.active == Some(id);
        // A menu can outlive another window changing the active layout.
        // Its action belongs to the row whose name the user clicked.
        let key = if active {
            "layouts.restore"
        } else {
            "layouts.apply"
        };
        let command = action(key, move || store::layouts::apply(id));
        let mut children = vec![command];
        if active {
            children.push(action("layouts.save_changes", store::layouts::save_active));
        }
        let rename = action_if(true, "layouts.rename", move || {
            crate::windows::layouts::open_rename(id)
        });
        let delete = action_if(!active, "layouts.delete", move || {
            crate::windows::layouts::confirm_delete(id)
        });
        children.extend([rename, Item::separator(), delete]);
        items.push(Item::submenu(name, children).checked(active).radio());
    }
    items.extend([Item::separator(), registered_action("layouts.save_as")]);
    menu("layouts.title", items)
}

fn active_tool_tab_item(key: &'static str, enabled: bool, detail: &'static str) -> Item {
    let action = crate::workbench::action(key);
    let item = with_shortcut(command(tr_string(key)(), enabled, action.run), key).keyed(key);
    if enabled {
        item
    } else {
        item.detail(tr_string(detail)())
    }
}

fn active_tool_resize_item(
    key: &'static str,
    availability: store::dock::ResizeAvailability,
) -> Item {
    let enabled = availability.enabled();
    let action = crate::workbench::action(key);
    let item = with_shortcut(command(tr_string(key)(), enabled, action.run), key).keyed(key);
    match availability.detail_key() {
        Some(detail) if !enabled => item.detail(tr_string(detail)()),
        _ => item,
    }
}

fn resize_menu(resize: store::dock::ResizeState) -> Item {
    menu(
        "window.resize",
        store::dock::ResizeDirection::ALL.map(|direction| {
            active_tool_resize_item(direction.action_key(), resize.get(direction))
        }),
    )
}

fn editor_stretch_item(
    direction: store::StretchDirection,
    availability: store::StretchAvailability,
) -> Item {
    let key = direction.action_key();
    let enabled = availability.enabled();
    let action = crate::workbench::action(key);
    let item = with_shortcut(
        command(tr_string(direction.label_key())(), enabled, action.run),
        key,
    )
    .keyed(key);
    match availability.detail_key() {
        Some(detail) if !enabled => item.detail(tr_string(detail)()),
        _ => item,
    }
}

fn editor_stretch_menu(state: store::StretchState) -> Item {
    menu(
        "editor.stretch",
        store::StretchDirection::ALL
            .map(|direction| editor_stretch_item(direction, state.get(direction))),
    )
}

fn move_to_menu(
    active: Option<store::dock::Tool>,
    current_slot: Option<store::dock::Slot>,
) -> Item {
    menu(
        "stripe.move_to",
        store::dock::LOCATIONS.map(|(target_slot, label_key)| {
            let action_key = store::dock::move_to_action_key(target_slot);
            let enabled = current_slot.is_some_and(|slot| slot != target_slot);
            with_shortcut(
                command(tr_string(label_key)(), enabled, move || {
                    if let Some(tool) = active {
                        store::dock::move_tool_to(tool, target_slot);
                        crate::workspace::presentation_assistant::record_action(action_key);
                    }
                }),
                action_key,
            )
            .keyed(action_key)
        }),
    )
    .disabled(current_slot.is_none())
}

fn active_tool_menu() -> Item {
    use store::dock::Mode;
    let state = store::dock::menu_state();
    let active = state.active;
    let has_side = state.has_visible_side;
    let mode = state.mode;
    let radio = move |key: &'static str, target: Mode| {
        let tool = active;
        action_if(active.is_some(), key, move || {
            if let Some(tool) = tool {
                tool.set_mode(target);
            }
        })
        .checked(mode == Some(target))
        .radio()
    };
    let can_group = state.can_group;
    let mut group_tabs = action_if(can_group, "window.group_tabs", move || {
        if let Some(tool) = active {
            store::dock::toggle_tabs_grouped(tool);
        }
    })
    .checked(state.grouped)
    .keyed("window.group_tabs");
    if !can_group {
        group_tabs = group_tabs.detail(tr_string("window.group_tabs_unavailable")());
    }
    let maximize_key = if state.maximized {
        "window.restore_tool"
    } else {
        "window.maximize_tool"
    };
    let maximize_enabled = state.maximize.enabled();
    let mut maximize = with_shortcut(
        command(tr_string(maximize_key)(), maximize_enabled, move || {
            if let Some(tool) = active {
                store::dock::toggle_maximize_tool(tool);
                crate::workspace::presentation_assistant::record_action("window.maximize_tool");
            }
        }),
        "window.maximize_tool",
    )
    .keyed("window.maximize_tool");
    if let Some(reason) = state.maximize.reason_key().filter(|_| !maximize_enabled) {
        maximize = maximize.detail(tr_string(reason)());
    }
    let can_select = active.is_some() && state.can_select_tabs;
    let hide_all_key = if !state.has_visible_tools && state.can_restore_all {
        "window.restore_all_tools"
    } else {
        "window.hide_all_tools"
    };
    let hide_all_enabled = state.has_visible_tools || state.can_restore_all;
    let hide_all_action = crate::workbench::action("window.hide_all_tools");
    let mut hide_all = with_shortcut(
        command(
            tr_string(hide_all_key)(),
            hide_all_enabled,
            hide_all_action.run,
        ),
        "window.hide_all_tools",
    )
    .keyed("window.hide_all_tools");
    if !hide_all_enabled {
        hide_all = hide_all.detail(tr_string("window.hide_all_tools_unavailable")());
    }
    menu(
        "window.active_tool",
        [
            menu(
                "stripe.view_mode",
                [
                    radio("dock.pinned", Mode::Dock),
                    radio("dock.unpinned", Mode::DockUnpinned),
                    radio("dock.undock", Mode::Undock),
                    radio("dock.float", Mode::Float),
                    radio("dock.window", Mode::Window),
                ],
            )
            .disabled(active.is_none()),
            move_to_menu(active, state.slot),
            group_tabs,
            resize_menu(state.resize).disabled(active.is_none()),
            maximize,
            Item::separator(),
            active_tool_tab_item(
                "window.select_next_tab",
                can_select,
                "window.select_next_tab_unavailable",
            ),
            active_tool_tab_item(
                "window.select_previous_tab",
                can_select,
                "window.select_previous_tab_unavailable",
            ),
            Item::separator(),
            active_tool_tab_item(
                "window.close_active_tab",
                active.is_some() && state.can_close_active,
                "window.close_active_tab_unavailable",
            ),
            active_tool_tab_item(
                "window.close_other_tabs",
                active.is_some() && state.can_close_other,
                "window.close_other_tabs_unavailable",
            ),
            active_tool_tab_item(
                "window.close_all_tabs",
                active.is_some() && state.can_close_all,
                "window.close_all_tabs_unavailable",
            ),
            Item::separator(),
            active_tool_tab_item(
                "window.hide_active_tool",
                active.is_some(),
                "window.resize_unavailable_inactive",
            ),
            active_tool_tab_item(
                "window.hide_side_tools",
                has_side,
                "window.hide_side_tools_unavailable",
            ),
            hide_all,
            active_tool_tab_item(
                "window.jump_to_last_tool",
                state.can_jump_last,
                "window.jump_to_last_tool_unavailable",
            ),
        ],
    )
    .disabled(active.is_none() && !has_side && !hide_all_enabled && !state.can_jump_last)
}

fn window_menu(
    layouts: Option<store::layouts::Entries>,
    document: bool,
    split: bool,
    stretch: store::StretchState,
) -> Item {
    let workspace = layouts.is_some();
    let mut items = vec![Item::role(Role::Minimize), Item::role(Role::Zoom)];
    if let Some(entries) = layouts {
        items.push(layouts_menu(entries));
        items.push(active_tool_menu());
    }
    items.push(Item::role(Role::ToggleFullScreen));
    if workspace {
        items.push(Item::separator());
        for (key, direction) in [
            ("editor.split_right", SplitDirection::Right),
            ("editor.split_down", SplitDirection::Down),
        ] {
            items.push(action_if(
                document && store::can_split_active(),
                key,
                move || {
                    if let Some(idx) = store::active_file_index() {
                        store::split_tab(idx, direction);
                    }
                },
            ));
        }
        items.extend(split_move_items());
        items.push(action_if(
            split,
            "editor.change_splitter_orientation",
            store::change_splitter_orientation,
        ));
        items.push(action_if(split, "editor.close_split", store::close_split));
        items.push(action_if(
            split,
            "editor.close_split_all",
            store::close_split_all,
        ));
        items.push(editor_maximize_item());
        items.push(editor_stretch_menu(stretch));
    }
    if workspace {
        let has_active_tab = document || crate::editor::covered_active();
        let tab_items = vec![
            action_if(
                document && store::can_split_active(),
                "editor.split_right",
                move || {
                    if let Some(idx) = store::active_file_index() {
                        store::split_tab(idx, SplitDirection::Right);
                    }
                },
            ),
            action_if(
                document && store::can_split_active(),
                "editor.split_down",
                move || {
                    if let Some(idx) = store::active_file_index() {
                        store::split_tab(idx, SplitDirection::Down);
                    }
                },
            ),
            registered_action("editor.split_move_right"),
            registered_action("editor.split_move_down"),
            action_if(
                split,
                "editor.change_splitter_orientation",
                store::change_splitter_orientation,
            ),
            action_if(split, "editor.close_split", store::close_split),
            action_if(split, "editor.close_split_all", store::close_split_all),
            editor_maximize_item(),
            editor_stretch_menu(stretch),
            Item::separator(),
            action_if(has_active_tab, "editor.close_tab", store::close_active_tab),
            action_if(
                store::active_file_index().is_some_and(|idx| {
                    store::can_close_target_other_tabs(
                        store::focused_group(),
                        store::TabTarget::File(idx),
                    )
                }),
                "tab_menu.close_others",
                || {
                    if let Some(idx) = store::active_file_index() {
                        store::close_target_other_tabs(
                            store::focused_group(),
                            store::TabTarget::File(idx),
                        );
                    }
                },
            ),
            action_if(
                store::can_close_all_tabs(store::focused_group()),
                "tab_menu.close_all",
                || store::close_group_all_tabs(store::focused_group()),
            ),
            active_tab_pin_item(document),
            action_if(
                store::can_close_read_only_tabs(store::focused_group()),
                "tab_menu.close_read_only",
                store::close_read_only_tabs,
            ),
            registered_action("editor.reopen_tab"),
            registered_action("editor.previous_splitter"),
            registered_action("editor.next_splitter"),
            Item::separator(),
            action("settings.editor_tabs", || {
                store::select_settings_page(store::SettingsPage::EditorTabs);
                store::set_settings_window_open(true);
            }),
        ];
        items.push(menu("settings.editor_tabs", tab_items));
        let has_live_toast = store::notices::has_live();
        items.push(menu(
            "tabs.notifications",
            [
                action_if(
                    has_live_toast,
                    "modals.close",
                    store::notices::dismiss_live_first,
                ),
                action_if(
                    has_live_toast,
                    "tab_menu.close_all",
                    store::notices::dismiss_live_all,
                ),
            ],
        ));
        items.push(menu(
            "tasks.title",
            [
                action("tasks.show", crate::workspace::tasks::show),
                action_if(
                    store::tasks::has_cancellable(),
                    "tasks.cancel_all",
                    store::tasks::cancel_all,
                ),
            ],
        ));
        let multiple_windows = crate::projects::window_count() > 1;
        items.push(Item::separator());
        items.push(action_if(multiple_windows, "project_window.next", || {
            crate::projects::focus_adjacent_window(true);
        }));
        items.push(action_if(
            multiple_windows,
            "project_window.previous",
            || {
                crate::projects::focus_adjacent_window(false);
            },
        ));
        if crate::projects::detached_origin().is_some() {
            items.push(action("project_window.merge", || {
                crate::projects::merge_detached_back();
            }));
        }
        items.push(registered_action("editor.previous_splitter"));
        items.push(registered_action("editor.next_splitter"));
    }
    items.extend([Item::separator(), Item::role(Role::Close)]);
    menu("menu.window", items)
}

fn menus(native: bool) -> impl Fn() -> Vec<Item> {
    // Do not rebuild native menus for every cursor move, log line or keypress.
    let context = computed(|| {
        let workspace = store::current_screen() == AppScreen::Workspace;
        (
            // NSH applies a locale change after the settings event. Track
            // the language used by t! so menu titles update in that frame.
            (
                nsh_core::element::locale(),
                crate::workbench::settings(),
                (
                    store::navigation::can_back(),
                    store::navigation::can_forward(),
                    store::navigation::can_last_edit(),
                    store::navigation::can_next_edit(),
                    store::navigation::has_marks(),
                ),
                workspace && store::can_reopen_tab(),
                workspace && crate::editor::editing::available(),
                workspace && crate::editor::editing::writable(),
                store::presentation_controls(),
                store::cpp::is_cpp(),
                store::cpp::cmake(),
                store::cpp::available(),
            ),
            workspace,
            (
                workspace
                    && store::active_file_index().is_some()
                    && !crate::editor::covered_active(),
                workspace
                    && store::active_file_index().is_some_and(|i| !store::format::tab_read_only(i)),
                workspace && crate::editor::covered_active(),
                workspace && crate::editor::navigation::can_open(),
                workspace.then(store::tree_ops::new_selection),
                store::active_file_index(),
                store::is_active_tab_pinned(),
            ),
            (
                store::activity(),
                store::cancelling(),
                store::debug_controls(),
                store::can_resume(),
                (
                    store::can_stop_debugging(),
                    store::debug_sessions::can_launch(),
                    store::debug_sessions::can_rerun(),
                    store::can_force_step_into(),
                    store::can_mute_breakpoints(),
                    store::breakpoints_muted(),
                    running_ids(),
                    store::run_output::selected(),
                    store::debug_sessions::selected(),
                ),
                store::run_output::can_stop(),
                store::can_reload(),
                (
                    store::testing::can_run(),
                    store::testing::can_rerun(),
                    store::testing::can_cover(),
                    store::testing::can_generate(),
                    store::can_smart_step(),
                    store::can_restart(),
                    store::can_jump(),
                ),
            ),
            (
                store::split_mode().is_some(),
                store::can_split_active(),
                store::stretch_state(),
            ),
            (
                store::selected_module_label(),
                profiles::sign_action(),
                profiles::mode(),
                store::arkui_x::targets(),
                store::arkui_x::allows_run(),
                store::arkui_x::allows_debug(),
                profiles::can_debug_active(),
                profiles::active_debug_disabled_reason(),
            ),
            store::native::projects(),
            (
                workspace && store::refactor::available(),
                workspace && store::source::available(),
                workspace && store::source::can_undo(),
                workspace && store::inspection::linter::git_available(),
            ),
            workspace && plugins::vcs::commit_available(),
            (
                store::other_recent_projects(),
                store::log_level(),
                store::breadcrumbs::position(),
                store::breadcrumbs::members(),
                store::status_bar_visible(),
                (store::toolbar_visible(), store::tool_window_bars_visible()),
                crate::theme::display::zoom(),
                (
                    distraction_free(),
                    store::presentation_mode_active(),
                    store::zen_mode_active(),
                    store::compact_mode(),
                    store::presentation_assistant_enabled(),
                    store::power_save_mode(),
                ),
                store::can_undo_plugin_workspace_edit(),
                store::can_redo_plugin_workspace_edit(),
                (plugins::menu_revision(), store::tool_running()),
            ),
            (
                crate::modals::is_open(),
                crate::maintenance::survey_available(),
                store::dock::menu_state(),
            ),
        )
    });
    move || {
        let (
            _,
            workspace,
            (document, can_rename, ..),
            busy,
            (split, _, stretch),
            _,
            _,
            refactor,
            git,
            _,
            (blocked, _, _),
        ) = context.get();
        let layouts = (workspace && !blocked).then(store::layouts::entries);
        untracked(|| {
            // Keep menu titles in place as dialogs open. Edit and native
            // window actions continue to target the focused child.
            let mut bar = vec![
                file(workspace, document, native).disabled(blocked),
                edit(workspace && !blocked).disabled(!native && blocked),
            ];
            if native {
                bar.insert(0, application());
            }
            if workspace {
                bar.extend(
                    workspace_menus(document, can_rename, busy.0.is_some(), refactor.0)
                        .map(|item| item.disabled(blocked)),
                );
            }
            let mut tools = vec![
                action("menu.sdk_manager", store::open_sdk_settings),
                action("menu.sdk_settings", store::open_toolchain_settings),
                action("plugins.title", plugins::open_manager),
                action(
                    "menu.open_device_manager",
                    crate::windows::device::open_local_manager,
                ),
                action("wireless.title", crate::windows::wireless::open),
                action("menu.refresh_devices", store::refresh_devices),
            ];
            if workspace {
                tools.insert(0, action("quality.title", crate::panels::quality::open));
                let mut external = store::external_tools()
                    .into_iter()
                    .map(|t| {
                        let a = t.action();
                        let label = if t.group.is_empty() {
                            t.name
                        } else {
                            format!("{} · {}", t.group, t.name)
                        };
                        command(label, !store::tool_running(), move || {
                            store::launch_tool(a.clone())
                        })
                    })
                    .collect::<Vec<_>>();
                if !external.is_empty() {
                    external.push(Item::separator());
                }
                external.push(action("developer.configure", || {
                    store::select_settings_page(store::SettingsPage::ExternalTools)
                }));
                tools.push(menu("settings_categories.external_tools", external));
                tools.extend([
                    action_if(
                        busy.0.is_none(),
                        "release.helper",
                        crate::windows::signing::open_rules,
                    ),
                    action("migration.title", store::migration::open),
                    action("migration.migrate_title", store::migration::open_migrate),
                    action("source.docs", store::source::reference::open_export),
                    registered_action("source.api"),
                    registered_action("coverage.import"),
                    action("device_tools.files", crate::windows::device::open_files),
                    action("device_tools.mirror", crate::windows::device::open_mirror),
                    action("kit.partner", store::kit::open_partners),
                    action("menu.open_ohpm", store::open_ohpm_window),
                ]);
                tools.push(view_debugging_menu());
            }
            use open_deveco_core::LogRecordLevel;
            tools.push(menu(
                "menu.language",
                crate::i18n::LanguageOption::ALL.into_iter().map(|lang| {
                    command(lang.native_name().to_string(), true, move || {
                        store::set_ui_language(lang)
                    })
                    .checked(store::ui_language() == lang)
                    .radio()
                }),
            ));
            tools.push(menu(
                "menu.log_level",
                [
                    (LogRecordLevel::Error, "welcome.log_error"),
                    (LogRecordLevel::Warning, "welcome.log_warning"),
                    (LogRecordLevel::Info, "welcome.log_info"),
                ]
                .into_iter()
                .map(|(level, key)| {
                    action(key, move || store::set_log_level(level))
                        .checked(store::log_level() == level)
                        .radio()
                }),
            ));
            bar.push(menu("menu.tools", tools).disabled(blocked));
            if workspace {
                use plugins::vcs::workflows::{self, Dialog};
                let entry = |page: Dialog| action(page.key(), move || workflows::show(page));
                let mut items = Vec::new();
                if git {
                    items.extend([
                        action("vcs.commit_tab", plugins::vcs::open),
                        action("vcs.push", workflows::push),
                        Item::separator(),
                        entry(Dialog::Update),
                        action("vcs.pull", workflows::pull),
                        action("vcs.fetch", workflows::fetch),
                        entry(Dialog::Rebase),
                        action("vcs.branches", || plugins::vcs::graph::open(None)),
                        entry(Dialog::Tag),
                        entry(Dialog::Reset),
                        entry(Dialog::Checkout),
                        entry(Dialog::NewWorktree),
                        entry(Dialog::Worktrees),
                        Item::separator(),
                    ]);
                } else {
                    items.extend([
                        action("vcs.init", || plugins::vcs::graph::open(None)),
                        Item::separator(),
                    ]);
                }
                items.push(action("vcs.open", plugins::vcs::graph::toggle));
                if git {
                    items.extend([
                        menu(
                            "vcs.patch_group",
                            [
                                entry(Dialog::Export),
                                entry(Dialog::Apply),
                                action("vcs.clipboard", workflows::clipboard),
                            ],
                        ),
                        menu(
                            "vcs.uncommitted_group",
                            [
                                entry(Dialog::Shelve),
                                action("vcs.show_shelf", || workflows::saved_list(true)),
                                entry(Dialog::Stash),
                                action("vcs.unstash", || workflows::saved_list(false)),
                            ],
                        ),
                        Item::separator(),
                        entry(Dialog::Remotes),
                        entry(Dialog::Operations),
                    ]);
                } else {
                    items.extend([
                        menu(
                            "vcs.patch_group",
                            [
                                entry(Dialog::Apply),
                                action("vcs.clipboard", workflows::clipboard),
                            ],
                        ),
                        Item::separator(),
                        entry(Dialog::Operations),
                    ]);
                }
                bar.push(menu("vcs.git", items).disabled(blocked));
            }
            bar.push(window_menu(layouts, document, split, stretch).disabled(!native && blocked));
            bar.push(
                menu(
                    "menu.help",
                    [
                        registered_action("learn.start"),
                        registered_action("source.api"),
                        {
                            let command = crate::workbench::action("workbench.commands");
                            action_if(
                                workspace && (command.enabled)(),
                                "menu.find_action",
                                command.run,
                            )
                        },
                        Item::separator(),
                        registered_action("learn.user_guide"),
                        action("welcome.learn", crate::welcome::show_learn),
                        check_updates_item(),
                        action("maintenance.issue", crate::maintenance::report),
                        survey_item(),
                        action("maintenance.logs", crate::maintenance::logs),
                        Item::separator(),
                        registered_action("tips.title"),
                        Item::separator(),
                        export_diagnostics_item(),
                        registered_action("maintenance.snapshot"),
                        Item::separator(),
                        menu(
                            "maintenance.tools",
                            [
                                registered_action("maintenance.snapshot"),
                                Item::separator(),
                                action("health.title", crate::welcome::show_diagnostics),
                                action("maintenance.plugins", plugins::show_diagnosis),
                            ],
                        ),
                        action(
                            "maintenance.memory_settings",
                            crate::maintenance::open_system,
                        ),
                        action("health.sdk_manager", store::open_sdk_manager),
                    ]
                    .into_iter()
                    .chain((!native).then(Item::separator))
                    .chain((!native).then(|| registered_action("maintenance.about"))),
                )
                .disabled(blocked),
            );
            for item in &mut bar {
                if let Some(key) = item.key {
                    if workspace && matches!(key, "menu.run" | "menu.tools") {
                        item.children
                            .extend(plugins::native_tools(key == "menu.run"));
                    }
                    if workspace && key == "menu.view" {
                        item.children.extend(plugins::tool_windows());
                    }
                    fn plugin_item(entry: plugins::PluginMenuEntry) -> Item {
                        match entry {
                            plugins::PluginMenuEntry::Action { name, enabled, run } => {
                                command(name, enabled, move || run())
                            }
                            plugins::PluginMenuEntry::Group {
                                name,
                                enabled,
                                children,
                            } => {
                                if enabled {
                                    Item::submenu(name, children.into_iter().map(plugin_item))
                                } else {
                                    Item::submenu(name, children.into_iter().map(plugin_item))
                                        .disabled(true)
                                }
                            }
                        }
                    }
                    let entries = plugins::main_menu_entries(key);
                    if !entries.is_empty() {
                        item.children.push(Item::separator());
                    }
                    for entry in entries {
                        item.children.push(plugin_item(entry));
                    }
                }
            }
            bar
        })
    }
}
pub(crate) fn install() {
    if nsh_core::element::os() != Os::MacOs {
        return;
    }
    let bar = menus(true);
    effect(move || {
        // Recording a shortcut must drop native key equivalents immediately:
        // macOS checks them before the focused view hears the key.
        let _recording = crate::workbench::recording();
        if crate::projects::active() {
            set_application_menu(bar().into_iter().map(Item::native).collect::<Vec<_>>());
        }
    });
}
