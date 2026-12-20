//! 标签页右键上下文菜单。

use nsh_core::prelude::*;

use crate::controls::{context_menu_action, context_submenu, menu_divider};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::store::{self, CopyPathKind, SplitDirection};

pub fn tab_context_menu_items(idx: usize) -> Vec<AnyElement> {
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
        context_menu_action(
            Some(Lucide::Columns2),
            tr("tab_menu.split_right"),
            None,
            || false,
            move || store::split_tab(idx, SplitDirection::Right),
        )
        .into_element(),
        context_menu_action(
            Some(Lucide::Rows2),
            tr("tab_menu.split_down"),
            None,
            || false,
            move || store::split_tab(idx, SplitDirection::Down),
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
            move || store::toggle_pin_tab(idx),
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
                    tr("compare.with_file"),
                    None,
                    || false,
                    move || {
                        if let Some(path) = store::tab_file_path(idx) {
                            super::compare::compare_with_picked_file(path);
                        }
                    },
                )
                .into_element(),
                context_menu_action(
                    None,
                    tr("compare.with_clipboard"),
                    None,
                    || false,
                    move || {
                        if let Some(path) = store::tab_file_path(idx) {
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
            || false,
            move || store::begin_rename_tab(idx),
        )
        .into_element(),
    ]
}
