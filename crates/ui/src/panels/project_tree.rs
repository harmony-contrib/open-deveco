//! 左侧工具栏：工程文件树（含展开箭头旋转、右键增删改）。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

use crate::controls::{
    context_menu_action, icon_button, item_background, lucide_icon, menu_divider, with_context_menu,
};
use crate::i18n::tr;
use crate::icons::Lucide;
use crate::store::{self, LeftToolTab};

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

fn project_tree_body(locate: Signal<u64>) -> impl IntoElement {
    let rows = crate::controls::rows::Rows::new();
    scroll()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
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
                        let row_btn = rows
                            .node(
                                move || rank.get(),
                                snapshot.depth,
                                row_focus,
                                move || expanded.map(|open| open.get()),
                                move || store::toggle_dir(toggle.clone()),
                            )
                            .tooltip(nsh_base::tooltip().child(text(path.display().to_string())))
                            .test_id(&format!("project-node:{}", snapshot.id))
                            .selected(selected)
                            .on_press(move || {
                                if is_dir {
                                    row_focus.focus();
                                    store::toggle_dir(node_id.clone());
                                } else if let Some(idx) = file_idx {
                                    crate::editor::activate_file(idx);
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
                                    .tooltip(nsh_base::tooltip().child(text(path)))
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
                        let mut menu_items = vec![
                            crate::controls::context_submenu(
                                Some(Lucide::Plus),
                                tr("menu.new"),
                                new_items,
                            )
                            .into_element(),
                        ];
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
                            menu_items.push(crate::plugins::vcs::file_menu(idx));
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
