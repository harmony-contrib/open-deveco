//! 左侧工具栏：工程文件树（含展开箭头旋转、右键增删改）。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::{
    FloatingMenuItem, context_menu_action, context_submenu, icon_button, item_background,
    lucide_icon, menu_divider, show_floating_context_menu, with_context_menu,
};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::store::{self, CopyPathKind, LeftToolTab, SplitDirection};

use super::resource_index::resource_index_body;
use super::search::search_panel_body;
use super::structure_outline::structure_outline_body;

pub fn left_explorer_panel() -> View {
    let locate = signal(0u64);
    let roomy = signal(false);
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().sidebar)
        .child(
            view()
                .h(px(40.0))
                .on_layout(move |b: &Bounds<Points>| roomy.set(b.size.width >= px(286.)))
                .flex_shrink_0()
                .px_2()
                .flex_row()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(move || theme().sidebar_border)
                .child(view_menu())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .child(when(
                            move || store::active_left_tab() == LeftToolTab::Project,
                            move || tree_actions(roomy, locate),
                        ))
                        .child(when(
                            move || store::active_left_tab() == LeftToolTab::Git,
                            crate::plugins::vcs::toolbar,
                        ))
                        .child(icon_button(
                            Lucide::Minus,
                            tr("explorer.hide_panel"),
                            || false,
                            store::toggle_left_sidebar,
                        )),
                ),
        )
        .child(when(
            move || store::active_left_tab() == LeftToolTab::Project,
            move || project_tree_body(locate),
        ))
        .child(when(
            move || store::active_left_tab() == LeftToolTab::Git,
            crate::plugins::vcs::sidebar,
        ))
        .child(when(
            move || store::active_left_tab() == LeftToolTab::Resource,
            resource_index_body,
        ))
        .child(when(
            move || store::active_left_tab() == LeftToolTab::Structure,
            structure_outline_body,
        ))
        .child(when(
            move || store::active_left_tab() == LeftToolTab::Search,
            search_panel_body,
        ))
        .child(when(
            || store::active_left_tab() == LeftToolTab::Cloud,
            super::cloud::sidebar,
        ))
}

fn view_menu() -> impl IntoElement {
    view().flex_1().min_w(px(0.)).child(
        crate::controls::popup_menu()
            .trigger(
                crate::controls::tool_title(
                    || store::active_left_tab().icon(),
                    || store::active_left_tab().label(),
                )
                .test_id("explorer.view")
                .h(px(28.))
                .px_1()
                .rounded(|| theme().radius)
                .hover(|s| s.bg(|| theme().accent))
                .child(lucide_icon(Lucide::ChevronDown, 12., || {
                    color(theme().muted_foreground)
                })),
            )
            .children(
                [
                    LeftToolTab::Project,
                    LeftToolTab::Resource,
                    LeftToolTab::Structure,
                    LeftToolTab::Search,
                    LeftToolTab::Cloud,
                ]
                .map(|tab| {
                    context_menu_action(
                        Some(tab.icon()),
                        tr(tab.i18n_key()),
                        None,
                        move || store::active_left_tab() == tab,
                        move || store::select_left_stripe_tab(tab),
                    )
                    .into_element()
                }),
            ),
    )
}

fn tree_actions(roomy: Signal<bool>, locate: Signal<u64>) -> impl IntoElement {
    let add = crate::controls::icon_menu(Lucide::Plus, "explorer.new_entry", 26.)
        .children(crate::windows::scaffold::menu(None))
        .child(crate::windows::transfer::imports(None))
        .child(menu_divider())
        .child(context_menu_action(
            Some(Lucide::FilePlus),
            tr("explorer.new_file"),
            None,
            || false,
            || store::begin_new_entry(String::new(), false),
        ))
        .child(context_menu_action(
            Some(Lucide::FolderPlus),
            tr("explorer.new_folder"),
            None,
            || false,
            || store::begin_new_entry(String::new(), true),
        ));

    let folds: [(Lucide, &str, fn()); 2] = [
        (
            Lucide::ChevronsUpDown,
            "explorer.expand_all",
            store::expand_all_dirs,
        ),
        (
            Lucide::ChevronsDownUp,
            "explorer.collapse_all",
            store::collapse_all_dirs,
        ),
    ];
    let options = crate::controls::icon_menu(Lucide::EllipsisVertical, "explorer.options", 26.)
        .children(folds.map(|(icon, key, action)| {
            when(
                move || !roomy.get(),
                move || context_menu_action(Some(icon), tr(key), None, || false, action),
            )
            .into_element()
        }))
        .child(context_menu_action(
            Some(Lucide::RefreshCw),
            tr("explorer.refresh"),
            None,
            || false,
            store::refresh_workspace_tree,
        ))
        .child(context_menu_action(
            Some(Lucide::FolderPlus),
            tr("vcs.attach"),
            None,
            || false,
            store::attach_folders,
        ));

    view()
        .flex_row()
        .items_center()
        .child(add)
        .child(view().w(px(1.)).h(px(18.)).mx_0p5().bg(|| theme().border))
        .child(crate::controls::command_button(
            Lucide::LocateFixed,
            "explorer.locate_file",
            || false,
            move || {
                store::locate_active_file();
                locate.update(|revision| *revision += 1);
            },
        ))
        .child(when(
            move || roomy.get(),
            move || {
                view().flex_row().children(folds.map(|(icon, key, action)| {
                    icon_button(icon, tr(key), || false, action).into_element()
                }))
            },
        ))
        .child(options)
}

fn tree_copy_path_submenu(path: &std::path::Path) -> AnyElement {
    let abs = path.to_path_buf();
    let rel = path.to_path_buf();
    let name = path.to_path_buf();
    context_submenu(
        Some(Lucide::Copy),
        tr("tab_menu.copy_path"),
        [
            context_menu_action(
                None,
                tr("tab_menu.copy_abs"),
                None,
                || false,
                move || store::copy_path(&abs, CopyPathKind::Absolute),
            )
            .into_element(),
            context_menu_action(
                None,
                tr("tab_menu.copy_rel"),
                None,
                || false,
                move || store::copy_path(&rel, CopyPathKind::Relative),
            )
            .into_element(),
            context_menu_action(
                None,
                tr("tab_menu.copy_name"),
                None,
                || false,
                move || store::copy_path(&name, CopyPathKind::FileName),
            )
            .into_element(),
        ],
    )
    .into_element()
}

fn tree_open_in_submenu(path: &std::path::Path, file_idx: Option<usize>) -> AnyElement {
    let fm_path = path.to_path_buf();
    let term_path = path.to_path_buf();
    let mut items = vec![
        context_menu_action(
            Some(Lucide::FolderOpen),
            tr("tab_menu.open_file_manager"),
            None,
            || false,
            move || store::open_path_in_file_manager(&fm_path),
        )
        .into_element(),
    ];
    if let Some(idx) = file_idx {
        items.push(
            context_menu_action(
                Some(Lucide::FileText),
                tr("tab_menu.open_system_app"),
                None,
                || false,
                move || store::open_in_system_app(idx),
            )
            .into_element(),
        );
    }
    items.push(
        context_menu_action(
            Some(Lucide::SquareTerminal),
            tr("tab_menu.open_terminal"),
            None,
            || false,
            move || store::open_path_in_terminal(&term_path),
        )
        .into_element(),
    );
    context_submenu(Some(Lucide::FolderOpen), tr("tab_menu.open_in"), items).into_element()
}

fn tree_local_history_submenu(idx: usize) -> AnyElement {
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
    .into_element()
}

fn tree_empty_context_menu() -> Vec<FloatingMenuItem> {
    let root_for_fm = store::current_project_root();
    let root_for_term = root_for_fm.clone();
    vec![
        FloatingMenuItem::action(
            Some(Lucide::FilePlus),
            nsh_core::t!("tree_menu.new_file"),
            None,
            false,
            || store::begin_new_entry(String::new(), false),
        ),
        FloatingMenuItem::action(
            Some(Lucide::FolderPlus),
            nsh_core::t!("tree_menu.new_folder"),
            None,
            false,
            || store::begin_new_entry(String::new(), true),
        ),
        FloatingMenuItem::divider(),
        FloatingMenuItem::action(
            Some(Lucide::FolderSearch),
            nsh_core::t!("menu.find_in_files"),
            {
                let key = crate::controls::command_shortcut_label("menu.find_in_files");
                (!key.is_empty()).then_some(key)
            },
            false,
            crate::workspace::find_in_files,
        ),
        FloatingMenuItem::submenu(
            Some(Lucide::FolderOpen),
            nsh_core::t!("tab_menu.open_in"),
            vec![
                FloatingMenuItem::action(
                    Some(Lucide::FolderOpen),
                    nsh_core::t!("tab_menu.open_file_manager"),
                    None,
                    false,
                    move || store::open_path_in_file_manager(&root_for_fm),
                ),
                FloatingMenuItem::action(
                    Some(Lucide::SquareTerminal),
                    nsh_core::t!("tab_menu.open_terminal"),
                    None,
                    false,
                    move || store::open_path_in_terminal(&root_for_term),
                ),
            ],
        ),
        FloatingMenuItem::divider(),
        FloatingMenuItem::action(
            Some(Lucide::RefreshCw),
            nsh_core::t!("explorer.refresh"),
            None,
            false,
            store::refresh_workspace_tree,
        ),
        FloatingMenuItem::action(
            Some(Lucide::ChevronsUpDown),
            nsh_core::t!("explorer.expand_all"),
            None,
            false,
            store::expand_all_dirs,
        ),
        FloatingMenuItem::action(
            Some(Lucide::ChevronsDownUp),
            nsh_core::t!("explorer.collapse_all"),
            None,
            false,
            store::collapse_all_dirs,
        ),
        FloatingMenuItem::action(
            Some(Lucide::FolderPlus),
            nsh_core::t!("vcs.attach"),
            None,
            false,
            store::attach_folders,
        ),
    ]
}

fn open_in_editor(index: usize) {
    store::keep_tab(store::split_focused(), index);
    crate::editor::activate_file(index);
}

fn project_tree_body(locate: Signal<u64>) -> impl IntoElement {
    let rows = crate::controls::rows::Rows::new();
    scroll()
        .test_id("project-tree-scroll")
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .on_context_menu(|ev: &ContextMenuEvent| {
            show_floating_context_menu(ev.page_position, tree_empty_context_menu());
        })
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .px_1p5()
                .pb_1p5()
                .flex_col()
                .child(each(
                    store::visible_tree_nodes,
                    |node| (node.id.clone(), node.file_index, node.root_path.clone()),
                    move |node, rank| {
                        let snapshot = node.get_untracked();
                        let indent = px((snapshot.depth * 18) as f32);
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

                        let icon_name = name.clone();
                        let expanded = is_dir
                            .then(|| computed(move || !store::is_dir_collapsed(&id_for_folder)));
                        let file_icon =
                            crate::plugins::file_icon(move || icon_name.clone(), lang, expanded);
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
                        let root_path = snapshot.root_path;
                        let folder_header = root_path.is_some();
                        let anchor = element_ref();
                        if file_idx.is_some() {
                            let active = computed(selected);
                            effect(move || {
                                if active.get() {
                                    locate.get();
                                    anchor.reveal(Default::default());
                                }
                            });
                        }

                        let path = store::tree_target(snapshot.id.as_str())
                            .map(|(root, relative)| root.join(relative))
                            .unwrap_or_else(|| snapshot.id.as_str().into());
                        let toggle = snapshot.id.clone();
                        let row_focus = element_ref();
                        let expansion = move || expanded.map(|open| open.get());
                        rows.bind(
                            move || rank.get(),
                            snapshot.depth,
                            row_focus,
                            expansion,
                            move || store::toggle_dir(toggle.clone()),
                        );
                        if let Some(idx) = file_idx {
                            // Arrow keys and single clicks both move the tree's
                            // focus. Neither should transfer it to the editor.
                            row_focus.on_focus_in(move || {
                                if store::active_file_index() != Some(idx) {
                                    store::preview_file(idx);
                                }
                            });
                        }
                        let row_btn = view()
                            .role(AccessibilityRole::TreeItem)
                            .focusable(true)
                            .element_ref(&row_focus)
                            .accessibility_state(move || AccessibilityState {
                                selected: selected(),
                                expanded: expansion(),
                                ..Default::default()
                            })
                            .tooltip(crate::controls::hint_tooltip(SharedString::from(
                                path.display().to_string(),
                            )))
                            .test_id(&format!("project-node:{}", snapshot.id))
                            .on_press(move |event: &PressEvent| {
                                if is_dir {
                                    row_focus.focus();
                                    store::toggle_dir(node_id.clone());
                                } else if let Some(idx) = file_idx {
                                    if event.clicks == 1 {
                                        row_focus.focus();
                                    } else {
                                        // Keyboard/assistive activation has no click count.
                                        open_in_editor(idx);
                                    }
                                }
                            })
                            .w_full()
                            .min_w(px(0.0))
                            .h(px(20.0))
                            .pl(indent)
                            .pr_2()
                            .flex_row()
                            .items_center()
                            .justify_start()
                            .gap_1()
                            .rounded(move || theme().radius)
                            .bg(move || item_background(selected(), false))
                            .hover(|s| s.bg(move || item_background(selected(), true)))
                            .focus_visible(|s| {
                                s.outline(px(2.0)).outline_color(move || theme().ring)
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
                                            .child(lucide_icon(
                                                Lucide::ChevronRight,
                                                12.0,
                                                move || color(theme().muted_foreground),
                                            ))
                                    },
                                )
                                .otherwise(|| view().w(px(14.0)).h(px(14.0))),
                            )
                            .child(if folder_header {
                                lucide_icon(Lucide::FolderRoot, 15., || color(theme().ring))
                                    .into_element()
                            } else {
                                file_icon.into_element()
                            })
                            .child(
                                text(name)
                                    .flex_shrink(if folder_header { 0. } else { 1. })
                                    .max_w(if folder_header {
                                        relative(0.52)
                                    } else {
                                        relative(1.)
                                    })
                                    .min_w(px(0.0))
                                    .font_weight(if folder_header {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_left()
                                    .truncate()
                                    .text_size(px(13.5))
                                    .line_height(LineHeight::Normal)
                                    .text_color(move || {
                                        if selected() {
                                            theme().sidebar_primary_foreground
                                        } else {
                                            file_idx
                                                .and_then(store::git::status)
                                                .map(crate::plugins::vcs::change_color)
                                                .unwrap_or_else(|| theme().sidebar_foreground)
                                        }
                                    }),
                            );
                        let row_btn = if let Some(path) = root_path {
                            row_btn.child(
                                text(path.clone())
                                    .flex_1()
                                    .min_w(px(0.))
                                    .ml_2()
                                    .truncate()
                                    .tooltip(crate::controls::hint_tooltip(path))
                                    .text_size(px(13.))
                                    .text_color(|| theme().muted_foreground),
                            )
                        } else {
                            row_btn
                        };

                        let mut new_items =
                            crate::windows::scaffold::menu(Some(target_dir_for_menu.clone()));
                        new_items.push(crate::windows::transfer::imports(Some(
                            target_dir_for_menu.clone(),
                        )));
                        new_items.extend([
                            menu_divider().into_element(),
                            context_menu_action(
                                Some(Lucide::FilePlus),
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
                                Some(Lucide::FolderPlus),
                                tr("tree_menu.new_folder"),
                                None,
                                || false,
                                move || store::begin_new_entry(target_dir_for_menu.clone(), true),
                            )
                            .into_element(),
                        ]);
                        let mut menu_items = Vec::new();
                        if let Some(idx) = file_idx {
                            menu_items.extend([
                                context_menu_action(
                                    Some(Lucide::FileCode),
                                    tr("context.open"),
                                    None,
                                    || false,
                                    move || open_in_editor(idx),
                                )
                                .into_element(),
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
                            ]);
                        }
                        menu_items.push(
                            context_submenu(Some(Lucide::Plus), tr("menu.new"), new_items)
                                .into_element(),
                        );
                        menu_items.extend([
                            tree_copy_path_submenu(&path),
                            tree_open_in_submenu(&path, file_idx),
                            context_menu_action(
                                Some(Lucide::FolderSearch),
                                tr("menu.find_in_files"),
                                None,
                                || false,
                                crate::workspace::find_in_files,
                            )
                            .into_element(),
                        ]);
                        if is_dir {
                            menu_items.extend(
                                store::transfer::directory_actions(&snapshot.id)
                                    .iter()
                                    .copied()
                                    .map(|mode| {
                                        crate::windows::transfer::entry(
                                            mode,
                                            Some(snapshot.id.to_string()),
                                        )
                                    }),
                            );
                            menu_items.push(
                                context_menu_action(
                                    Some(Lucide::RefreshCw),
                                    tr("explorer.refresh"),
                                    None,
                                    || false,
                                    store::refresh_workspace_tree,
                                )
                                .into_element(),
                            );
                        }
                        if let Some(idx) = file_idx {
                            if store::native::interface_file(idx) {
                                menu_items.push(
                                    context_menu_action(
                                        Some(Lucide::Hammer),
                                        tr("menu.generate_interface"),
                                        None,
                                        store::build_busy,
                                        move || store::native::generate_interface(idx),
                                    )
                                    .into_element(),
                                );
                            }
                            menu_items.push(menu_divider().into_element());
                            menu_items.push(tree_local_history_submenu(idx));
                            menu_items.push(crate::plugins::vcs::file_menu(idx));
                            let cmp_path = path.clone();
                            let cmp_sel = path.clone();
                            let cmp_clip = path.clone();
                            let mut compare_items = vec![
                                context_menu_action(
                                    None,
                                    tr("compare.select"),
                                    None,
                                    || false,
                                    move || {
                                        crate::editor::compare::select_for_compare(cmp_sel.clone())
                                    },
                                )
                                .into_element(),
                            ];
                            if crate::editor::compare::has_selected() {
                                compare_items.push(
                                    context_menu_action(
                                        None,
                                        tr("compare.with_selected"),
                                        None,
                                        || false,
                                        move || {
                                            crate::editor::compare::compare_with_selected(
                                                cmp_path.clone(),
                                            )
                                        },
                                    )
                                    .into_element(),
                                );
                            }
                            compare_items.push(
                                context_menu_action(
                                    None,
                                    tr("compare.with_clipboard"),
                                    None,
                                    || false,
                                    move || {
                                        crate::editor::compare::compare_with_clipboard(
                                            cmp_clip.clone(),
                                        )
                                    },
                                )
                                .into_element(),
                            );
                            menu_items.push(
                                context_submenu(
                                    Some(Lucide::GitCompare),
                                    tr("compare.title"),
                                    compare_items,
                                )
                                .into_element(),
                            );
                            menu_items.push(
                                context_menu_action(
                                    Some(Lucide::Pencil),
                                    tr("tree_menu.rename_file"),
                                    None,
                                    || false,
                                    move || store::begin_rename_tab(idx),
                                )
                                .into_element(),
                            );
                        }
                        if !folder_header
                            && (is_dir || store::source::script(&path))
                            && path.starts_with(store::current_project_root())
                        {
                            menu_items.push(
                                context_menu_action(
                                    None,
                                    tr("source.move"),
                                    Some("F6"),
                                    || false,
                                    move || store::source::move_entry(path.clone(), None),
                                )
                                .into_element(),
                            );
                        }
                        if !folder_header {
                            menu_items.push(menu_divider().into_element());
                            menu_items.push(
                                context_menu_action(
                                    Some(Lucide::Trash),
                                    tr("tree_menu.delete"),
                                    None,
                                    || false,
                                    move || store::begin_delete_entry(rel_for_delete.clone()),
                                )
                                .into_element(),
                            );
                        }
                        if is_dir && snapshot.name == "media" {
                            let tree_dir = snapshot.id.to_string();
                            menu_items.push(menu_divider().into_element());
                            menu_items.push(
                                context_menu_action(
                                    Some(Lucide::Layers),
                                    tr("media.icon_title"),
                                    None,
                                    || false,
                                    move || {
                                        if let Some((root, relative)) =
                                            store::tree_target(&tree_dir)
                                        {
                                            crate::store::open_layered_icon(Some(
                                                root.join(relative),
                                            ));
                                        }
                                    },
                                )
                                .into_element(),
                            );
                        }
                        menu_items.push(crate::plugins::menu_items(
                            "projectTree.context",
                            crate::plugins::Target::Tree {
                                name: snapshot.name,
                                is_dir,
                            },
                        ));
                        let renaming =
                            move || file_idx.is_some() && file_idx == store::rename_target();
                        let delete_id = snapshot.id.clone();
                        let label = delete_id.clone();
                        let id = snapshot.id;
                        view()
                            .flex_col()
                            .w_full()
                            .min_w(px(0.))
                            .element_ref(&anchor)
                            .child(when(
                                move || store::deleting_entry(&delete_id),
                                move || crate::modals::entry::delete(anchor, &label),
                            ))
                            .child(
                                view()
                                    .h(move || px(if renaming() { 0. } else { 20. }))
                                    .overflow_hidden()
                                    .child(with_context_menu(row_btn, menu_items)),
                            )
                            .child(when(renaming, move || {
                                crate::modals::entry::field(snapshot.depth, true)
                            }))
                            .child(when(
                                move || is_dir && store::creating_in(&id),
                                move || crate::modals::entry::field(snapshot.depth + 1, false),
                            ))
                    },
                )),
        )
}
