//! 标签页右键上下文菜单。

use nsh_core::prelude::*;

use crate::controls::{command_menu_action, context_menu_action, context_submenu, menu_divider};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::store::{self, CopyPathKind, GroupId, SplitDirection};

fn can_close_side(split: impl Into<GroupId>, index: usize, left: bool) -> bool {
    let tabs = store::group_tabs(split);
    let Some(pos) = tabs.iter().position(|&i| i == index) else {
        return false;
    };
    let side = if left { &tabs[..pos] } else { &tabs[pos + 1..] };
    side.iter().any(|&i| !store::is_tab_pinned(i))
}

fn cannot_compare(index: usize) -> bool {
    store::format::tab_read_only(index)
        || store::tab_file_path(index).is_none_or(|p| !store::format::is_text(&p))
}

pub(super) fn tab_context_menu_items(idx: usize, split: impl Into<GroupId>) -> Vec<AnyElement> {
    let split = split.into();
    let focus = move || store::focus_group(split);
    vec![
        command_menu_action(None, "editor.close_tab", move || {
            focus();
            store::close_tab(idx)
        })
        .into_element(),
        context_menu_action(
            None,
            tr("tab_menu.close_others"),
            None,
            move || !store::can_close_other_tabs(split, idx),
            move || {
                focus();
                store::close_other_tabs(idx)
            },
        )
        .into_element(),
        context_menu_action(
            None,
            tr("tab_menu.close_left"),
            None,
            move || !can_close_side(split, idx, true),
            move || {
                focus();
                store::close_side_tabs(idx, true)
            },
        )
        .into_element(),
        context_menu_action(
            None,
            tr("tab_menu.close_right"),
            None,
            move || !can_close_side(split, idx, false),
            move || {
                focus();
                store::close_side_tabs(idx, false)
            },
        )
        .into_element(),
        context_menu_action(
            None,
            tr("tab_menu.close_all"),
            None,
            move || !store::can_close_all_tabs(split),
            move || {
                focus();
                store::close_all_tabs()
            },
        )
        .into_element(),
        context_menu_action(
            None,
            tr("tab_menu.close_unmodified"),
            None,
            move || !store::can_close_unmodified_tabs(split),
            move || {
                focus();
                store::close_unmodified_tabs()
            },
        )
        .into_element(),
        command_menu_action(
            Some(Lucide::RotateCcwClock),
            "editor.reopen_tab",
            move || {
                focus();
                store::reopen_tab();
            },
        )
        .disabled(|| !store::can_reopen_tab())
        .into_element(),
        menu_divider().into_element(),
        command_menu_action(
            Some(Lucide::LocateFixed),
            "explorer.locate_file",
            move || {
                focus();
                store::select_file(idx);
                store::locate_active_file();
            },
        )
        .into_element(),
        context_submenu(
            Some(Lucide::Copy),
            tr("tab_menu.copy_path"),
            [
                context_menu_action(
                    None,
                    tr("tab_menu.copy_abs"),
                    None,
                    || false,
                    move || {
                        store::copy_tab_path(idx, CopyPathKind::Absolute);
                    },
                )
                .into_element(),
                context_menu_action(
                    None,
                    tr("tab_menu.copy_path_line"),
                    None,
                    move || !store::can_copy_path_line(idx, split),
                    move || store::copy_path_line(idx, split),
                )
                .into_element(),
                context_menu_action(
                    None,
                    tr("tab_menu.copy_rel"),
                    None,
                    || false,
                    move || {
                        store::copy_tab_path(idx, CopyPathKind::Relative);
                    },
                )
                .into_element(),
                context_menu_action(
                    None,
                    tr("tab_menu.copy_name"),
                    None,
                    || false,
                    move || {
                        store::copy_tab_path(idx, CopyPathKind::FileName);
                    },
                )
                .into_element(),
            ],
        )
        .into_element(),
        menu_divider().into_element(),
        command_menu_action(Some(Lucide::Columns2), "editor.split_right", move || {
            focus();
            store::split_tab(idx, SplitDirection::Right)
        })
        .disabled(move || !store::can_split_tab(idx))
        .into_element(),
        command_menu_action(Some(Lucide::Rows2), "editor.split_down", move || {
            focus();
            store::split_tab(idx, SplitDirection::Down)
        })
        .disabled(move || !store::can_split_tab(idx))
        .into_element(),
        command_menu_action(
            Some(Lucide::Columns2),
            "editor.split_move_right",
            move || {
                focus();
                store::split_and_move_tab(idx, split, SplitDirection::Right)
            },
        )
        .disabled(move || !store::can_split_tab(idx))
        .into_element(),
        command_menu_action(Some(Lucide::Rows2), "editor.split_move_down", move || {
            focus();
            store::split_and_move_tab(idx, split, SplitDirection::Down)
        })
        .disabled(move || !store::can_split_tab(idx))
        .into_element(),
        context_menu_action(
            None,
            tr("tab_menu.move_opposite_group"),
            None,
            move || store::group_ids().len() < 2,
            move || {
                focus();
                store::move_tab_to_opposite(idx, split)
            },
        )
        .into_element(),
        context_menu_action(
            Some(Lucide::AppWindow),
            tr("tab_menu.move_new_window"),
            None,
            move || store::tab_file_path(idx).is_none() || store::is_tab_dirty(idx),
            move || {
                focus();
                store::detach_tab(idx, split)
            },
        )
        .into_element(),
        context_menu_action(
            Some(Lucide::RotateCcwClock),
            tr("tab_menu.merge_window"),
            None,
            move || crate::projects::detached_origin().is_none(),
            store::merge_detached_window,
        )
        .into_element(),
        menu_divider().into_element(),
        context_menu_action(
            Some(Lucide::Pin),
            move || -> SharedString {
                if store::is_tab_pinned(idx) {
                    nsh_core::t!("tab_menu.unpin_tab").into()
                } else {
                    nsh_core::t!("tab_menu.pin_tab").into()
                }
            },
            None,
            || false,
            move || {
                focus();
                store::keep_tab(split, idx);
                store::toggle_pin_tab(idx)
            },
        )
        .into_element(),
        menu_divider().into_element(),
        context_submenu(
            Some(Lucide::FolderOpen),
            tr("tab_menu.open_in"),
            [
                context_menu_action(
                    Some(Lucide::FolderOpen),
                    tr("tab_menu.open_file_manager"),
                    None,
                    || false,
                    move || store::open_in_file_manager(idx),
                )
                .into_element(),
                context_menu_action(
                    Some(Lucide::FileText),
                    tr("tab_menu.open_system_app"),
                    None,
                    || false,
                    move || store::open_in_system_app(idx),
                )
                .into_element(),
                context_menu_action(
                    Some(Lucide::SquareTerminal),
                    tr("tab_menu.open_terminal"),
                    None,
                    || false,
                    move || store::open_in_terminal(idx),
                )
                .into_element(),
            ],
        )
        .into_element(),
        menu_divider().into_element(),
        context_submenu(
            Some(Lucide::RotateCcwClock),
            tr("tab_menu.local_history"),
            [
                context_menu_action(
                    Some(Lucide::RotateCcwClock),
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
            ],
        )
        .into_element(),
        crate::plugins::vcs::file_menu(idx),
        context_submenu(
            Some(Lucide::GitCompare),
            tr("compare.title"),
            [
                context_menu_action(
                    None,
                    tr("compare.select"),
                    None,
                    move || cannot_compare(idx),
                    move || {
                        if let Some(path) =
                            store::tab_file_path(idx).filter(|_| !cannot_compare(idx))
                        {
                            super::compare::select_for_compare(path);
                        }
                    },
                )
                .into_element(),
                context_menu_action(
                    None,
                    tr("compare.with_selected"),
                    None,
                    move || cannot_compare(idx) || !super::compare::has_selected(),
                    move || {
                        if let Some(path) =
                            store::tab_file_path(idx).filter(|_| !cannot_compare(idx))
                        {
                            super::compare::compare_with_selected(path);
                        }
                    },
                )
                .into_element(),
                context_menu_action(
                    None,
                    tr("compare.with_file"),
                    None,
                    move || cannot_compare(idx),
                    move || {
                        if let Some(path) =
                            store::tab_file_path(idx).filter(|_| !cannot_compare(idx))
                        {
                            super::compare::compare_with_picked_file(path);
                        }
                    },
                )
                .into_element(),
                context_menu_action(
                    None,
                    tr("compare.with_clipboard"),
                    None,
                    move || cannot_compare(idx),
                    move || {
                        if let Some(path) =
                            store::tab_file_path(idx).filter(|_| !cannot_compare(idx))
                        {
                            super::compare::compare_with_clipboard(path);
                        }
                    },
                )
                .into_element(),
            ],
        )
        .into_element(),
        menu_divider().into_element(),
        context_menu_action(
            Some(Lucide::Pencil),
            tr("tab_menu.rename_file"),
            None,
            move || store::format::tab_read_only(idx),
            move || store::begin_rename_tab(idx),
        )
        .into_element(),
    ]
}
