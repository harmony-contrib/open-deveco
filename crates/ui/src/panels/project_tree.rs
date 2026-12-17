//! 左侧工具栏：工程文件树（含展开箭头旋转、右键增删改）。

use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::LanguageId;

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
                .flex_shrink_0()
                .px_2()
                .flex_row()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(move || theme().sidebar_border)
                .child(
                    text(move || store::active_left_tab().label())
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(13.0))
                        .line_height(LineHeight::Normal)
                        .font_weight(FontWeight::BOLD)
                        .text_color(move || theme().sidebar_foreground),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_0p5()
                        .child(when(
                            move || store::active_left_tab() == LeftToolTab::Project,
                            || {
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_0p5()
                                    .child(icon_button(
                                        Lucide::FilePlus,
                                        tr("explorer.new_file"),
                                        || false,
                                        || store::begin_new_entry(String::new(), false),
                                    ))
                                    .child(icon_button(
                                        Lucide::FolderPlus,
                                        tr("explorer.new_folder"),
                                        || false,
                                        || store::begin_new_entry(String::new(), true),
                                    ))
                                    .child(icon_button(
                                        Lucide::LocateFixed,
                                        tr("explorer.locate_file"),
                                        || false,
                                        store::locate_active_file,
                                    ))
                                    .child(icon_button(
                                        Lucide::ChevronsDownUp,
                                        tr("explorer.collapse_all"),
                                        || false,
                                        store::collapse_all_dirs,
                                    ))
                                    .child(icon_button(
                                        Lucide::RefreshCw,
                                        tr("explorer.refresh"),
                                        || false,
                                        store::refresh_workspace_tree,
                                    ))
                            },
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
            project_tree_body,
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
}

fn project_tree_body() -> impl IntoElement {
    scroll()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(
            view()
                .w_full()
                .min_w(px(0.0))
                .p_1p5()
                .flex_col()
                .gap_0p5()
                .child(each(
                    store::visible_tree_nodes,
                    |node| (node.id.clone(), node.file_index),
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

                        let fallback = match lang {
                            Some(LanguageId::Json5) => Lucide::Braces,
                            _ => Lucide::FileCode,
                        };

                        let icon_name = name.clone();
                        let expanded = is_dir
                            .then(|| computed(move || !store::is_dir_collapsed(&id_for_folder)));
                        let file_icon = crate::plugins::file_icon(
                            move || icon_name.clone(),
                            fallback,
                            expanded,
                            move |tint| {
                                if selected() {
                                    color(theme().sidebar_primary_foreground)
                                } else if let Some(tint) = tint {
                                    color(tint)
                                } else if is_dir {
                                    color(theme().ring)
                                } else {
                                    color(theme().muted_foreground)
                                }
                            },
                        );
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
                        let folder_header = store::folder_header(&rel_for_delete);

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
                            .h(px(27.0))
                            .pl(indent)
                            .pr_2()
                            .flex_row()
                            .items_center()
                            .justify_start()
                            .gap_1p5()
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
                            .child(file_icon)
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
                                            theme().sidebar_primary_foreground
                                        } else {
                                            file_idx
                                                .and_then(store::git::status)
                                                .map(crate::plugins::vcs::change_color)
                                                .unwrap_or_else(|| theme().sidebar_foreground)
                                        }
                                    }),
                            );

                        let mut menu_items = vec![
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
                        ];
                        if let Some(idx) = file_idx {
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
                        menu_items.push(crate::plugins::menu_items(
                            "projectTree.context",
                            crate::plugins::Target::Tree {
                                name: snapshot.name,
                                is_dir,
                            },
                        ));
                        with_context_menu(row_btn, menu_items)
                    },
                )),
        )
}
