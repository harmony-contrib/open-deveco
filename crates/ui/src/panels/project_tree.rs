//! 左侧工具栏：工程文件树（含展开箭头旋转、右键增删改）。

use crate::controls::{icon_menu_check_action, icon_menu_radio_action};
use crate::store::{
    ProjectTreeNode as Node,
    tree_ops::{self, Edit},
    tree_view::{self, Mode},
};
use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::element::{KeyOptions, list, on_key_with};
use nsh_core::prelude::*;

use open_deveco_core::ImageConvertFormat;

use crate::controls::{
    FloatingMenuItem, context_menu_action, context_submenu, icon_button, item_background,
    lucide_icon, menu_divider, show_floating_context_menu, with_context_menu,
};
use crate::i18n::tr;
use crate::icons::{Lucide, module_icon, outline_icon};
use crate::store::{self, CopyPathKind, LeftToolTab, SplitDirection};

use super::resource_index::resource_index_body;
use super::search::search_panel_body;
use super::structure_outline::structure_outline_body;

pub fn left_explorer_panel() -> View {
    let locate = signal(0u64);
    let roomy = signal(false);
    let revision = computed(tree_view::revision);
    let nodes = computed(move || {
        revision.get();
        untracked(store::visible_tree_nodes)
    });
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(move || theme().sidebar)
        .child(super::on_header_double_click(
            view()
                .h(move || px(crate::theme::display::dock_header_height()))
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
                            move || tree_actions(roomy, locate, nodes),
                        ))
                        .child(when(
                            move || store::active_left_tab() == LeftToolTab::Structure,
                            super::structure_outline::toolbar,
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
        ))
        .child(when(
            move || {
                store::active_left_tab() == LeftToolTab::Project
                    && tree_view::plugin_view().is_some()
            },
            crate::plugins::project_view::panel,
        ))
        .child(when(
            move || {
                store::active_left_tab() == LeftToolTab::Project
                    && tree_view::plugin_view().is_none()
            },
            move || project_tree_body(locate, nodes),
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
        .child(when(
            || store::active_left_tab() == LeftToolTab::OhpmIndex,
            super::ohpm_index::body,
        ))
        .child(when(
            || store::active_left_tab() == LeftToolTab::Bookmarks,
            super::bookmarks::panel,
        ))
        .child(when(
            || store::active_left_tab() == LeftToolTab::ProgrammingAgent,
            super::programming_agent::left_panel,
        ))
}

fn view_key(mode: Mode) -> &'static str {
    match mode {
        Mode::Project => "tabs.project",
        Mode::ProjectFiles => "explorer.project_files",
        Mode::OpenFiles => "explorer.open_files",
        Mode::Problems => "explorer.problems",
        Mode::Ohos => "explorer.ohos",
    }
}

fn view_menu() -> impl IntoElement {
    let active = computed(store::active_left_tab);
    view().flex_1().min_w(px(0.)).child(dynamic(move || {
        let tab = active.get();
        let title = crate::controls::title_row(
            move || -> SharedString {
                if tab == LeftToolTab::Project {
                    if let Some(title) = crate::plugins::project_view::view_title() {
                        title.into()
                    } else {
                        nsh_core::t!(view_key(tree_view::mode())).into()
                    }
                } else {
                    tab.label()
                }
            },
            (tab != LeftToolTab::Project).then(|| tab.icon().into_reactive()),
        )
        .test_id("explorer.view")
        .h(move || px(crate::theme::display::explorer_view_button_height()))
        .px_1();
        if tab != LeftToolTab::Project {
            return title.into_element();
        }
        let mut entries: Vec<AnyElement> = [
            Mode::Project,
            Mode::ProjectFiles,
            Mode::OpenFiles,
            Mode::Problems,
            Mode::Ohos,
        ]
        .into_iter()
        .map(|mode| {
            icon_menu_radio_action(
                move || tree_view::plugin_view().is_none() && tree_view::mode() == mode,
                tr(view_key(mode)),
                move || tree_view::set_mode(mode),
            )
            .into_element()
        })
        .collect();
        let views = crate::plugins::project_view::custom_views();
        if !views.is_empty() {
            entries.push(menu_divider().into_element());
            for view in views {
                let provider = view.provider;
                let id = view.id;
                let select_provider = provider.clone();
                let select_id = id.clone();
                let check_provider = provider.clone();
                let check_id = id.clone();
                let label = view.title;
                let label2 = label.clone();
                entries.push(
                    icon_menu_radio_action(
                        move || {
                            tree_view::plugin_view_provider() == check_provider
                                && tree_view::plugin_view().as_deref() == Some(check_id.as_str())
                        },
                        move || SharedString::from(label2.clone()),
                        move || {
                            crate::plugins::project_view::select_view(&select_provider, &select_id)
                        },
                    )
                    .into_element(),
                );
            }
        }
        crate::controls::popup_menu()
            .trigger(
                title
                    .accessible(true)
                    .label(move || {
                        if let Some(title) = crate::plugins::project_view::view_title() {
                            SharedString::from(title)
                        } else {
                            SharedString::from(nsh_core::t!(view_key(tree_view::mode())))
                        }
                    })
                    .focusable(true)
                    .cursor_pointer()
                    .rounded(|| theme().radius)
                    .hover(|s| s.bg(|| theme().accent))
                    .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                    .child(lucide_icon(Lucide::ChevronDown, 12., || {
                        color(theme().muted_foreground)
                    })),
            )
            .children(entries)
            .into_element()
    }))
}

fn new_items(directory: Option<String>, labels: [&'static str; 2]) -> Vec<AnyElement> {
    let mut items = crate::windows::scaffold::menu(directory.clone());
    items.push(crate::windows::transfer::imports(directory.clone()));
    items.push(menu_divider().into_element());
    for (icon, label, is_dir) in [
        (Lucide::FilePlus, labels[0], false),
        (Lucide::FolderPlus, labels[1], true),
    ] {
        let target = directory.clone().unwrap_or_default();
        items.push(
            context_menu_action(
                Some(icon),
                tr(label),
                None,
                || false,
                move || store::begin_new_entry(target.clone(), is_dir),
            )
            .into_element(),
        );
    }
    let templates = store::editor_pref(|p| {
        p.customization
            .file_templates
            .items()
            .iter()
            .filter(|v| {
                v.file.extension != "ets"
                    && !(v.name == "C++ Source File"
                        && v.file.extension == "cpp"
                        && v.file.text.is_empty()
                        && v.children.is_empty())
            })
            .map(|v| v.name.clone())
            .collect::<Vec<_>>()
    });
    if !templates.is_empty() {
        items.push(menu_divider().into_element());
        for name in templates {
            let target = directory.clone().unwrap_or_default();
            items.push(
                context_menu_action(
                    Some(Lucide::FileCode),
                    SharedString::from(name.clone()),
                    None,
                    || false,
                    move || store::begin_template(target.clone(), &name),
                )
                .into_element(),
            );
        }
    }
    items
}

fn tree_actions(
    roomy: Signal<bool>,
    locate: Signal<u64>,
    nodes: Memo<Vec<Node>>,
) -> impl IntoElement {
    let add = crate::controls::icon_menu(Lucide::Plus, "explorer.new_entry", 26.).child(dynamic(
        move || {
            untracked(|| {
                // Snapshot the visible selection when the menu opens. A logical
                // group or an active tab absent from this view has no destination.
                let directory = nodes.with(|rows| {
                    tree_ops::selected_node(rows)
                        .filter(|node| !tree_view::external(&node.id))
                        .map(|node| parent(node).to_string())
                });
                new_items(directory, ["explorer.new_file", "explorer.new_folder"])
            })
        },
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
    let sort_options = open_deveco_core::TreeSortMode::ALL.map(|mode| {
        icon_menu_radio_action(
            move || tree_view::sort_mode() == mode,
            tr(mode.i18n_key()),
            move || tree_view::set_sort_mode(mode),
        )
    });
    let nesting_rules = [
        (tree_view::NestRule::LockFiles, "explorer.nest_lock_files"),
        (
            tree_view::NestRule::Declarations,
            "explorer.nest_declarations",
        ),
        (tree_view::NestRule::Headers, "explorer.nest_headers"),
    ]
    .map(|(rule, key)| {
        icon_menu_check_action(
            move || tree_view::nesting_rule(rule),
            tr(key),
            move || tree_view::toggle_nesting_rule(rule),
        )
    });
    let options = crate::controls::icon_menu(Lucide::EllipsisVertical, "explorer.options", 26.)
        .child(icon_menu_check_action(
            tree_view::follow,
            tr("explorer.follow"),
            tree_view::toggle_follow,
        ))
        .child(icon_menu_check_action(
            tree_view::compact,
            tr("explorer.compact"),
            tree_view::toggle_compact,
        ))
        .child(icon_menu_check_action(
            tree_view::show_excluded,
            tr("explorer.excluded"),
            tree_view::toggle_excluded,
        ))
        .child(icon_menu_check_action(
            tree_view::show_members,
            tr("explorer.show_members"),
            tree_view::toggle_show_members,
        ))
        .child(icon_menu_check_action(
            tree_view::file_nesting,
            tr("explorer.file_nesting"),
            tree_view::toggle_file_nesting,
        ))
        .children(nesting_rules)
        .child(icon_menu_check_action(
            tree_view::single_click_open,
            tr("explorer.single_click_open"),
            tree_view::toggle_single_click_open,
        ))
        .child(icon_menu_check_action(
            tree_view::folders_always_on_top,
            tr("explorer.folders_on_top"),
            tree_view::toggle_folders_always_on_top,
        ))
        .children(sort_options)
        .child(context_menu_action(
            Some(Lucide::Layers),
            tr("explorer.load_unload_modules"),
            None,
            || false,
            tree_view::open_module_load_dialog,
        ))
        .child(context_menu_action(
            Some(Lucide::FilePlus),
            tr("explorer.new_scratch"),
            None,
            || false,
            store::scratch::open_create,
        ))
        .child(menu_divider())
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

fn tree_local_history_submenu(path: &std::path::Path, directory: bool) -> AnyElement {
    let history = path.to_owned();
    let label = history.clone();
    context_submenu(
        Some(Lucide::RotateCcwClock),
        tr("tab_menu.local_history"),
        [
            context_menu_action(
                Some(Lucide::RotateCcwClock),
                tr("tab_menu.show_local_history"),
                None,
                || false,
                move || store::open_history_path(&history, directory, false),
            )
            .into_element(),
            context_menu_action(
                None,
                tr("tab_menu.put_label"),
                None,
                || false,
                move || store::open_history_path(&label, directory, true),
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
        FloatingMenuItem::action(
            Some(Lucide::FilePlus),
            nsh_core::t!("explorer.new_scratch"),
            None,
            false,
            store::scratch::open_create,
        ),
        FloatingMenuItem::action(
            Some(Lucide::Layers),
            nsh_core::t!("explorer.load_unload_modules"),
            None,
            false,
            tree_view::open_module_load_dialog,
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
        FloatingMenuItem::action(
            Some(Lucide::GitCompare),
            nsh_core::t!("compare.files"),
            None,
            false,
            crate::editor::compare::compare_two_files_dialog,
        ),
        FloatingMenuItem::action(
            Some(Lucide::GitCompare),
            nsh_core::t!("compare.directories"),
            None,
            false,
            crate::editor::compare::compare_directories_dialog,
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

fn media_convert_eligible(path: &std::path::Path, format: ImageConvertFormat) -> bool {
    if let Some(ext) = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
    {
        return matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp")
            && ext != format.extension();
    }
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("media"))
}

fn open_in_editor(index: usize) {
    store::keep_tab(store::focused_group(), index);
    crate::editor::activate_file(index);
}

fn parent(node: &Node) -> SharedString {
    // Logical parents can be configuration groups or merged test roots.
    // The node's scanner ID always retains the physical root and directory.
    if node.is_dir {
        node.id.clone()
    } else {
        node.id
            .rsplit_once('/')
            .map(|(dir, _)| SharedString::from(dir.to_owned()))
            .unwrap_or_default()
    }
}
fn rename(id: &SharedString, file: Option<usize>) {
    if let Some(index) = file {
        store::begin_rename_tab(index);
    } else {
        tree_ops::begin(id, Edit::Rename);
    }
}
fn move_entry(id: &SharedString, is_dir: bool) {
    if tree_view::external(id) {
        return;
    }
    if let Some(path) = tree_view::path(id)
        && (is_dir || store::source::relocatable(&path))
        && path.starts_with(store::current_project_root())
    {
        store::source::move_to_directory(path, None);
    } else {
        tree_ops::begin(id, Edit::Move);
    }
}
fn cloud_resource_for_directory(
    path: &std::path::Path,
) -> Option<open_deveco_core::cloud::Resource> {
    use open_deveco_core::cloud::{Kind, Resource};
    let cloud_root = path.ancestors().find(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("cloudProgram"))
    })?;
    if path == cloud_root {
        return Some(Resource {
            kind: Kind::Program,
            name: "CloudProgram".into(),
            path: path.to_path_buf(),
        });
    }
    let relative = path.strip_prefix(cloud_root).ok()?;
    let parts: Vec<_> = relative
        .components()
        .filter_map(|part| part.as_os_str().to_str())
        .collect();
    match parts.as_slice() {
        ["cloudfunctions", name] => Some(Resource {
            kind: Kind::Function,
            name: name.to_string(),
            path: path.to_path_buf(),
        }),
        ["clouddb", "objecttypes"] => None,
        ["arkdata", "utd"] => Some(Resource {
            kind: Kind::ArkDataUtd,
            name: "ArkData".into(),
            path: path.to_path_buf(),
        }),
        _ => None,
    }
}

fn compare_submenu(path: &std::path::Path, is_dir: bool) -> AnyElement {
    let selected = path.to_path_buf();
    let paired = path.to_path_buf();
    let picker = path.to_path_buf();
    let clipboard = path.to_path_buf();
    let mut items = vec![
        context_menu_action(
            None,
            tr("compare.select"),
            None,
            || false,
            move || crate::editor::compare::select_for_compare_kind(selected.clone(), is_dir),
        )
        .into_element(),
    ];
    if crate::editor::compare::has_selected() {
        items.push(
            context_menu_action(
                None,
                tr("compare.with_selected"),
                None,
                || false,
                move || crate::editor::compare::compare_with_selected_kind(paired.clone(), is_dir),
            )
            .into_element(),
        );
    }
    if is_dir {
        items.push(
            context_menu_action(
                None,
                tr("compare.with_folder"),
                None,
                || false,
                move || crate::editor::compare::compare_with_picked_folder(picker.clone()),
            )
            .into_element(),
        );
    } else {
        items.push(
            context_menu_action(
                None,
                tr("compare.with_file"),
                None,
                || false,
                move || crate::editor::compare::compare_with_picked_file(picker.clone()),
            )
            .into_element(),
        );
        items.push(
            context_menu_action(
                None,
                tr("compare.with_clipboard"),
                None,
                || false,
                move || crate::editor::compare::compare_with_clipboard(clipboard.clone()),
            )
            .into_element(),
        );
    }
    context_submenu(Some(Lucide::GitCompare), tr("compare.title"), items).into_element()
}

fn scratch_group_menu() -> Vec<AnyElement> {
    vec![
        crate::controls::command_menu_action(
            Some(Lucide::FilePlus),
            "explorer.new_scratch",
            store::scratch::open_create,
        )
        .into_element(),
    ]
}

fn scratch_file_menu(name: String, path: std::path::PathBuf) -> Vec<AnyElement> {
    let open = name.clone();
    let rename_name = name.clone();
    let rename_path = path.clone();
    let delete_name = name;
    let delete_path = path.clone();
    let copy_path = path;
    vec![
        context_menu_action(
            Some(Lucide::FileCode),
            tr("context.open"),
            None,
            || false,
            move || store::scratch::open(&open),
        )
        .into_element(),
        menu_divider().into_element(),
        context_menu_action(
            Some(Lucide::Pencil),
            tr("explorer.rename_scratch"),
            None,
            || false,
            move || store::scratch::open_rename(&rename_name, rename_path.clone()),
        )
        .into_element(),
        context_menu_action(
            Some(Lucide::Trash),
            tr("explorer.delete_scratch"),
            None,
            || false,
            move || store::scratch::open_delete(&delete_name, delete_path.clone()),
        )
        .into_element(),
        menu_divider().into_element(),
        context_menu_action(
            Some(Lucide::Copy),
            tr("tab_menu.copy_abs"),
            None,
            || false,
            move || store::copy_path(&copy_path, CopyPathKind::Absolute),
        )
        .into_element(),
    ]
}

fn menu_items(snapshot: Node) -> Vec<AnyElement> {
    let file_idx = snapshot.file_index;
    let is_dir = snapshot.is_dir;
    let folder_header = snapshot.root_path.is_some();
    let target = parent(&snapshot);
    let Some(path) = tree_view::path(&snapshot.id) else {
        return Vec::new();
    };
    let mut menu_items = Vec::new();
    let selected = crate::editor::compare::selected_compare_paths();
    if selected.len() == 2 {
        let all_dirs = selected.iter().all(|(_, is_dir)| *is_dir);
        let key = if all_dirs {
            "compare.directories"
        } else {
            "compare.files"
        };
        menu_items.push(
            context_menu_action(
                Some(Lucide::GitCompare),
                tr(key),
                None,
                || false,
                move || crate::editor::compare::compare_selected_paths(&selected),
            )
            .into_element(),
        );
        menu_items.push(menu_divider().into_element());
    }
    if let Some(line) = snapshot.member_line {
        if let Some(idx) = file_idx {
            menu_items.push(
                context_menu_action(
                    Some(Lucide::FileCode),
                    tr("context.open"),
                    None,
                    || false,
                    move || store::open_tree_member(idx, line),
                )
                .into_element(),
            );
        }
        return menu_items;
    }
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
                move || !store::can_split_tab(idx),
                move || store::split_tab(idx, SplitDirection::Right),
            )
            .into_element(),
            context_menu_action(
                Some(Lucide::Rows2),
                tr("tab_menu.split_down"),
                None,
                move || !store::can_split_tab(idx),
                move || store::split_tab(idx, SplitDirection::Down),
            )
            .into_element(),
            context_menu_action(
                Some(Lucide::WandSparkles),
                tr("menu.code_format"),
                None,
                || false,
                move || {
                    open_in_editor(idx);
                    store::format_active_file();
                },
            )
            .into_element(),
            context_menu_action(
                Some(Lucide::ListFilter),
                tr("vision.optimize"),
                None,
                || false,
                move || {
                    open_in_editor(idx);
                    store::optimize_imports();
                },
            )
            .into_element(),
            menu_divider().into_element(),
        ]);
    }
    if tree_view::external(&snapshot.id) {
        menu_items.extend([
            tree_copy_path_submenu(&path),
            tree_open_in_submenu(&path, file_idx),
        ]);
        return menu_items;
    }
    let new_items = new_items(
        Some(target.to_string()),
        ["tree_menu.new_file", "tree_menu.new_folder"],
    );
    menu_items.push(context_submenu(Some(Lucide::Plus), tr("menu.new"), new_items).into_element());
    let directory = if is_dir {
        path.clone()
    } else {
        path.parent().unwrap_or(&path).to_owned()
    };
    if snapshot.root_path.is_some() || store::is_module_root(&snapshot.id) {
        menu_items.push(
            context_menu_action(
                Some(Lucide::Layers),
                tr("explorer.load_unload_modules"),
                None,
                || false,
                tree_view::open_module_load_dialog,
            )
            .into_element(),
        );
    }
    menu_items.extend([
        tree_copy_path_submenu(&path),
        tree_open_in_submenu(&path, file_idx),
        context_menu_action(
            Some(Lucide::FolderSearch),
            tr("menu.find_in_files"),
            None,
            || false,
            move || super::search::open_directory(directory.clone()),
        )
        .into_element(),
    ]);

    if !folder_header {
        let cut = snapshot.id.clone();
        let copy = cut.clone();
        menu_items.extend([
            menu_divider().into_element(),
            context_menu_action(
                None,
                tr("menu.cut"),
                None,
                || false,
                move || tree_ops::copy(&cut, false),
            )
            .into_element(),
            context_menu_action(
                Some(Lucide::Copy),
                tr("menu.copy"),
                None,
                || false,
                move || tree_ops::copy(&copy, true),
            )
            .into_element(),
        ]);
    }
    menu_items.push(
        context_menu_action(
            None,
            tr("menu.paste"),
            None,
            || !tree_ops::ready(),
            move || tree_ops::paste(&target),
        )
        .into_element(),
    );
    if !folder_header {
        let duplicate = snapshot.id.clone();
        menu_items.push(
            context_menu_action(
                None,
                tr("tree_menu.duplicate"),
                None,
                || false,
                move || tree_ops::begin(&duplicate, Edit::Duplicate),
            )
            .into_element(),
        );
    }
    if is_dir {
        if let Some(name) = store::arkui_x::eligible(&path) {
            let choice = |key, android, ios| {
                let name = name.clone();
                context_menu_action(
                    Some(Lucide::Smartphone),
                    tr(key),
                    None,
                    store::arkui_x::converting,
                    move || store::arkui_x::convert(name.clone(), android, ios),
                )
                .into_element()
            };
            menu_items.push(if store::arkui_x::has_bridge() {
                choice("cross.convert", true, true)
            } else {
                context_submenu(
                    Some(Lucide::Smartphone),
                    tr("cross.convert"),
                    [
                        choice("cross.platforms", true, true),
                        choice("cross.android_only", true, false),
                        choice("cross.ios_only", false, true),
                    ],
                )
                .into_element()
            });
        }
        menu_items.push(crate::plugins::vcs::directory_menu(&path));
        menu_items.push(compare_submenu(&path, true));
        menu_items.extend(
            store::transfer::directory_actions(&snapshot.id)
                .iter()
                .copied()
                .map(|mode| crate::windows::transfer::entry(mode, Some(snapshot.id.to_string()))),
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
    if is_dir {
        menu_items.push(tree_local_history_submenu(&path, true));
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
        menu_items.push(tree_local_history_submenu(&path, false));
        menu_items.push(crate::plugins::vcs::file_menu(idx));
        menu_items.push(compare_submenu(&path, false));
    }
    if !folder_header {
        let rename_id = snapshot.id.clone();
        let move_id = rename_id.clone();
        let delete_id = rename_id.clone();
        menu_items.extend([
            menu_divider().into_element(),
            context_menu_action(
                Some(Lucide::Pencil),
                tr("tree_menu.rename_file"),
                Some("F2"),
                || false,
                move || rename(&rename_id, file_idx),
            )
            .into_element(),
            context_menu_action(
                None,
                tr("source.move"),
                Some("F6"),
                || false,
                move || move_entry(&move_id, is_dir),
            )
            .into_element(),
            context_menu_action(
                Some(Lucide::Trash),
                tr("tree_menu.delete"),
                None,
                || false,
                move || tree_ops::begin_delete(&delete_id),
            )
            .into_element(),
        ]);
    }
    if is_dir
        && path.components().any(|part| {
            part.as_os_str()
                .to_str()
                .is_some_and(|name| name.eq_ignore_ascii_case("cloudProgram"))
        })
    {
        let cloud_path = path.clone();
        let deploy_path = path.clone();
        let mut actions = vec![
            context_menu_action(
                Some(Lucide::Upload),
                tr("cloud.deploy_program"),
                None,
                || false,
                move || {
                    store::cloud::deploy(open_deveco_core::cloud::Resource {
                        kind: open_deveco_core::cloud::Kind::Program,
                        name: "CloudProgram".into(),
                        path: deploy_path.clone(),
                    });
                },
            )
            .into_element(),
            context_menu_action(
                Some(Lucide::Table2),
                tr("cloud.sync_schema"),
                None,
                || false,
                store::cloud::sync_schema,
            )
            .into_element(),
            context_menu_action(
                Some(Lucide::FileBraces),
                tr("cloud.generate_models"),
                None,
                || false,
                store::cloud::generate_models,
            )
            .into_element(),
            context_menu_action(
                Some(Lucide::Database),
                tr("cloud.deploy_arkdata"),
                None,
                || false,
                store::cloud::deploy_arkdata,
            )
            .into_element(),
        ];
        if let Some(resource) = cloud_resource_for_directory(&cloud_path) {
            let first = actions.remove(0);
            actions.insert(
                0,
                context_menu_action(
                    Some(Lucide::Upload),
                    tr("cloud.deploy_resource"),
                    None,
                    || false,
                    move || store::cloud::deploy(resource.clone()),
                )
                .into_element(),
            );
            // Keep the Cloud Program entry available even on nested folders.
            actions.insert(1, first);
        }
        menu_items.push(
            context_submenu(Some(Lucide::CloudDownload), tr("cloud.context"), actions)
                .into_element(),
        );
    }
    if is_dir && path.ends_with("media") {
        let tree_dir = snapshot.id.to_string();
        menu_items.push(menu_divider().into_element());
        menu_items.push(
            context_menu_action(
                Some(Lucide::Layers),
                tr("media.icon_title"),
                None,
                || false,
                move || {
                    if let Some((root, relative)) = store::tree_target(&tree_dir) {
                        crate::store::open_layered_icon(Some(root.join(relative)));
                    }
                },
            )
            .into_element(),
        );
    }
    if let Some((root, paths)) = tree_ops::selection_paths(&snapshot.id) {
        let show = |format| {
            paths
                .iter()
                .any(|path| media_convert_eligible(path, format))
        };
        let webp = show(ImageConvertFormat::WebP);
        let png = show(ImageConvertFormat::Png);
        if webp || png {
            menu_items.push(menu_divider().into_element());
            if webp {
                let root = root.clone();
                let targets = paths.clone();
                menu_items.push(
                    context_menu_action(
                        Some(Lucide::FileImage),
                        tr("media.convert_webp_menu"),
                        None,
                        || false,
                        move || {
                            store::open_image_convert(
                                root.clone(),
                                targets.clone(),
                                ImageConvertFormat::WebP,
                            );
                        },
                    )
                    .into_element(),
                );
            }
            if png {
                let root = root.clone();
                let targets = paths.clone();
                menu_items.push(
                    context_menu_action(
                        Some(Lucide::FileImage),
                        tr("media.convert_png_menu"),
                        None,
                        || false,
                        move || {
                            store::open_image_convert(
                                root.clone(),
                                targets.clone(),
                                ImageConvertFormat::Png,
                            );
                        },
                    )
                    .into_element(),
                );
            }
        }
    }
    menu_items.push(crate::plugins::menu_items(
        "projectTree.context",
        crate::plugins::Target::Tree {
            name: snapshot.name,
            is_dir,
        },
    ));

    menu_items
}
#[derive(Clone, Copy)]
struct Tree {
    nodes: Memo<Vec<Node>>,
    errors: Memo<std::collections::HashSet<std::path::PathBuf>>,
    list: ElementRef,
    focus: Signal<Option<SharedString>>,
    mounted: Stored<std::collections::HashMap<SharedString, ElementRef>>,
}

fn project_tree_body(locate: Signal<u64>, nodes: Memo<Vec<Node>>) -> impl IntoElement {
    crate::plugins::project_view::watch(nodes);
    let list_ref = element_ref();
    let tree = Tree {
        nodes,
        errors: computed(tree_view::error_paths),
        list: list_ref,
        focus: signal(None),
        mounted: stored(std::collections::HashMap::new()),
    };
    let active = computed(store::active_file_index);
    let follow = computed(tree_view::follow);
    let reveal = move |index: usize| {
        untracked(|| {
            if let Some((rank, id)) = nodes.with(|rows| {
                rows.iter()
                    .enumerate()
                    .find(|(_, n)| n.file_index == Some(index))
                    .map(|(i, n)| (i, n.id.clone()))
            }) {
                tree_ops::follow(&id);
                tree.reveal(rank, &id);
            }
        });
    };
    effect(move || {
        if follow.get()
            && let Some(index) = active.get()
        {
            reveal(index);
        }
    });
    effect(move || {
        if locate.get() != 0
            && let Some(index) = active.get_untracked()
        {
            reveal(index);
        }
    });
    let creating = computed(store::creation_parent);
    let pinned = computed(move || {
        creating
            .get()
            .filter(|id| !nodes.with(|rows| rows.iter().any(|node| node.is_dir && &node.id == id)))
    });
    effect(move || {
        if let Some(id) = creating.get()
            && let Some(rank) = nodes.with(|rows| rows.iter().position(|node| node.id == id))
        {
            tree.reveal(rank, &id);
        }
    });
    let rows = list(
        move || nodes.with(Vec::len),
        move |position| {
            let row = computed(move || nodes.with(|rows| rows.get(position.index()).cloned()));
            dynamic(move || row.get().map(|node| untracked(|| project_row(node, tree))))
        },
    )
    .keys(move || {
        let row_h = crate::theme::display::tree_row_height() as u32;
        nodes.with(|rows| {
            rows.iter()
                .map(|row| SharedString::from(format!("{}:{row_h}", row.id)))
                .collect::<Vec<_>>()
        })
    })
    .estimated_item_size(move || px(crate::theme::display::tree_row_height()))
    .element_ref(&list_ref)
    .test_id("project-tree-scroll")
    .flex_1()
    .w_full()
    .min_w(px(0.))
    .min_h(px(0.))
    .on_context_menu(|ev: &ContextMenuEvent| {
        show_floating_context_menu(ev.page_position, tree_empty_context_menu())
    });
    view()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .w_full()
        .flex_col()
        // A filtered or logical tree may omit the physical directory entirely.
        // Keep its entry field in the current view, above the virtual rows.
        .child(when(
            move || pinned.with(Option::is_some),
            move || {
                view()
                    .w_full()
                    .flex_col()
                    .flex_shrink_0()
                    .px_1p5()
                    .child(
                        text(move || {
                            let dir = pinned
                                .get()
                                .and_then(|id| tree_view::path(&id))
                                .unwrap_or_default();
                            format!(
                                "{}{}",
                                nsh_core::t!("modals.parent_dir_prefix"),
                                dir.display()
                            )
                        })
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                        .truncate(),
                    )
                    .child(crate::modals::entry::field(0, false))
            },
        ))
        .child(rows)
        .child(when(
            move || store::loading::tree_loading() && nodes.with(Vec::is_empty),
            || {
                crate::modals::loading::inline_placeholder("project-tree-loading", || {
                    let detail = store::loading::current().detail;
                    if detail.is_empty() {
                        tr("loading.scanning_files")()
                    } else {
                        detail
                    }
                })
            },
        ))
        .child(when(
            move || {
                !store::loading::tree_loading()
                    && nodes.with(Vec::is_empty)
                    && creating.get().is_none()
                    && matches!(tree_view::mode(), Mode::OpenFiles | Mode::Problems)
            },
            || {
                view()
                    .absolute()
                    .inset_0()
                    .pointer_events(nsh_core::PointerEvents::None)
                    .items_center()
                    .justify_center()
                    .child(
                        text(|| {
                            tr(if tree_view::mode() == Mode::OpenFiles {
                                "explorer.empty_open_files"
                            } else {
                                "explorer.empty_problems"
                            })()
                        })
                        .text_size(px(13.))
                        .text_color(|| theme().muted_foreground),
                    )
            },
        ))
}

impl Tree {
    fn reveal(self, rank: usize, id: &SharedString) {
        if let Some(anchor) = self.mounted.with(|m| m.get(id).copied()) {
            anchor.reveal(Default::default());
        } else {
            self.list.scroll_to_index(
                rank as u32,
                nsh_core::geometry::percentage(0.5),
                px(0.),
                false,
            );
        }
    }

    fn navigate(self, node: &Node, key: &str) {
        let shift = key.starts_with("shift+");
        let key = key.trim_start_matches("shift+");
        if (node.is_dir || node.expandable)
            && matches!(
                (key, store::is_dir_collapsed(&node.id)),
                ("left", false) | ("right", true)
            )
        {
            store::toggle_dir(node.id.clone());
            return;
        }
        let destination = self.nodes.with(|rows| {
            let rank = rows.iter().position(|row| row.id == node.id)?;
            let next = match key {
                "home" => 0,
                "end" => rows.len().checked_sub(1)?,
                "up" => rank.checked_sub(1)?,
                "down" => rank + 1,
                "left" => rows[..rank]
                    .iter()
                    .rposition(|row| row.depth < node.depth)?,
                "right" if rows.get(rank + 1)?.depth > node.depth => rank + 1,
                _ => return None,
            };
            Some((next, rows.get(next)?.clone()))
        });
        if let Some((next, row)) = destination {
            tree_ops::select(&row.id, shift, false);
            self.reveal(next, &row.id);
            self.focus.set(Some(row.id));
            if !shift && let Some(index) = row.file_index {
                store::preview_file(index);
            }
        }
    }
    fn bind(self, node: Node, anchor: ElementRef) -> Signal<bool> {
        let mounted_id = node.id.clone();
        self.mounted.with(|m| m.insert(mounted_id.clone(), anchor));
        cleanup(move || {
            self.mounted.try_with(|m| {
                if m.get(&mounted_id) == Some(&anchor) {
                    m.remove(&mounted_id);
                }
            });
        });
        let focused = signal(false);
        let id = node.id.clone();
        effect(move || {
            if self.focus.with(|n| n.as_ref() == Some(&id)) {
                // A virtual row may have just entered the viewport. Its
                // native focus handle becomes available after mount.
                let target = id.clone();
                nsh_core::element::after_render(move || {
                    if self.mounted.try_with(|m| m.get(&target) == Some(&anchor)) == Some(true)
                        && self.focus.get_untracked().as_ref() == Some(&target)
                    {
                        self.focus.set(None);
                        anchor.focus();
                    }
                });
            }
        });
        anchor.on_focus_in(move || focused.set(true));
        anchor.on_focus_out(move || focused.set(false));
        let node = stored(node);
        effect(move || {
            if !focused.get() {
                return;
            }
            for key in [
                "up",
                "down",
                "shift+up",
                "shift+down",
                "left",
                "right",
                "home",
                "end",
                "f2",
                "f6",
                "delete",
                "backspace",
                "mod+x",
                "mod+c",
                "mod+v",
                "mod+d",
            ] {
                on_key_with(
                    key,
                    KeyOptions {
                        for_focus: true,
                        repeat: key.ends_with("up") || key.ends_with("down"),
                        ..Default::default()
                    },
                    move |_| {
                        let node = node.with(|n| n.clone());
                        let id = &node.id;
                        match key {
                            "up" | "down" | "shift+up" | "shift+down" | "left" | "right"
                            | "home" | "end" => self.navigate(&node, key),
                            _ if node.member_line.is_some() => (),
                            _ if id.starts_with("/scratches/") => {
                                let name = id.strip_prefix("/scratches/").unwrap_or_default();
                                if let Some(file) = store::scratch::list_entry(name) {
                                    match key {
                                        "f2" => store::scratch::open_rename(
                                            &file.name,
                                            file.path.clone(),
                                        ),
                                        "delete" | "backspace" => store::scratch::open_delete(
                                            &file.name,
                                            file.path.clone(),
                                        ),
                                        _ => (),
                                    }
                                }
                            }
                            _ if tree_view::external(id) => (),
                            "mod+v" => tree_ops::paste(&parent(&node)),
                            _ if node.root_path.is_some() => (),
                            "f2" => rename(id, node.file_index),
                            "f6" => move_entry(id, node.is_dir),
                            "delete" | "backspace" => tree_ops::begin_delete(id),
                            "mod+x" | "mod+c" => tree_ops::copy(id, key == "mod+c"),
                            "mod+d" => tree_ops::begin(id, Edit::Duplicate),
                            _ => (),
                        }
                    },
                );
            }
        });
        focused
    }
}

struct TreeDrag(SharedString);
fn drop_target(row: View, parent: SharedString) -> View {
    let target = parent.clone();
    row.can_drop(move |value: &DragValue| {
        value
            .downcast_ref::<TreeDrag>()
            .is_some_and(|source| source.0 != target)
    })
    .on_drop(move |event: &DragEvent| {
        if let Some(source) = event.value.downcast_ref::<TreeDrag>()
            && let Some(batch) = tree_ops::drag(&source.0)
        {
            tree_ops::drop_into(&batch, &parent);
        }
    })
}
fn project_row(snapshot: Node, tree: Tree) -> impl IntoElement {
    let indent = px((snapshot.depth * 18) as f32);
    let is_dir = snapshot.is_dir;
    let node_id = snapshot.id.clone();
    let id_for_chevron = snapshot.id.clone();
    let id_for_folder = snapshot.id.clone();
    let file_idx = snapshot.file_index;
    let lang = snapshot.language;
    let name = snapshot.name.clone();

    let selected_id = node_id.clone();
    let selected = computed(move || tree_ops::selected(&selected_id, file_idx));
    let selected = move || selected.get();
    let icon_name = name.clone();
    let expanded = is_dir.then(|| computed(move || !store::is_dir_collapsed(&id_for_folder)));
    let directory_role = snapshot.directory_role;
    let file_icon = crate::plugins::project_tree_icon(
        move || icon_name.clone(),
        lang,
        expanded,
        directory_role,
    );
    let module_kind = snapshot.module_kind;
    let module_unloaded = snapshot.module_unloaded;
    let member_line = snapshot.member_line;
    let member_kind = snapshot.member_kind.clone();
    let expandable = snapshot.expandable;
    let semantic_icon = module_kind
        .map(|kind| module_icon(kind, module_unloaded))
        .or_else(|| member_kind.as_deref().map(outline_icon));
    let scratch_name = snapshot.id.strip_prefix("/scratches/").map(str::to_owned);
    let scratch_file = scratch_name.as_deref().and_then(store::scratch::list_entry);

    let root_path = snapshot.root_path.clone();
    let folder_header = root_path.is_some();
    let anchor = element_ref();
    let path = tree_view::path(&snapshot.id);
    let virtual_group = path.is_none() && tree_view::plugin_meta(&snapshot.id).is_none();
    let tooltip = path
        .as_ref()
        .map(|path| SharedString::from(path.display().to_string()));
    let tooltip_base = tooltip.map(|value| value.to_string());
    let tip_id = snapshot.id.clone();
    let tip_fallback = snapshot.name.to_string();
    let tooltip_text = computed(move || {
        let mut parts: Vec<String> = Vec::new();
        if let Some(base) = &tooltip_base {
            parts.push(base.clone());
        }
        if let Some(meta) = tree_view::plugin_meta(&tip_id) {
            if !meta.tooltip.is_empty() {
                parts.push(meta.tooltip.clone());
            } else if tooltip_base.is_none() && !meta.path.is_empty() {
                parts.push(meta.path.clone());
            }
        }
        if let Some(deco) = crate::plugins::project_view::decoration(&tip_id)
            && !deco.tooltip.is_empty()
        {
            parts.push(deco.tooltip);
        }
        if parts.is_empty() && !tip_fallback.is_empty() {
            parts.push(tip_fallback.clone());
        }
        SharedString::from(parts.join("\n"))
    });
    let decoration_id = snapshot.id.clone();
    let decoration = computed(move || crate::plugins::project_view::decoration(&decoration_id));
    let deco = move || decoration.get();
    let path = path.unwrap_or_default();
    let error_path = path.clone();
    let cut_id = snapshot.id.clone();
    let plugin_click_id = snapshot.id.clone();
    let row_focus = element_ref();
    let expansion = move || expanded.map(|open| open.get());
    let focused = tree.bind(snapshot.clone(), row_focus);
    let inactive_selection = move || selected() && !focused.get();
    let row_btn = view()
        .role(AccessibilityRole::TreeItem)
        .focusable(true)
        .element_ref(&row_focus)
        .accessibility_state(move || AccessibilityState {
            selected: selected(),
            expanded: expansion(),
            ..Default::default()
        })
        .tooltip(crate::controls::hint_tooltip(tooltip_text))
        .test_id(&format!("project-node:{}", snapshot.id))
        .on_press(move |event: &PressEvent| {
            let toggle = event.modifiers.ctrl || event.modifiers.cmd;
            tree_ops::select(&node_id, event.modifiers.shift, toggle);
            if event.modifiers.shift || toggle {
                row_focus.focus();
                return;
            }
            if let Some(meta) = tree_view::plugin_meta(&plugin_click_id) {
                row_focus.focus();
                if !meta.command.is_empty() {
                    let owner = tree_view::plugin_owner(&plugin_click_id).unwrap_or_default();
                    crate::plugins::project_view::run_provider_command(&owner, &meta.command);
                    return;
                }
                if !meta.path.is_empty() {
                    store::open_diagnostic_location(
                        store::current_project_root().join(&meta.path),
                        1,
                        1,
                    );
                    return;
                }
            }
            if let Some(name) = scratch_name.as_deref() {
                row_focus.focus();
                store::scratch::open(name);
            } else if is_dir {
                row_focus.focus();
                store::toggle_dir(node_id.clone());
            } else if let Some(line) = member_line {
                if let Some(idx) = file_idx {
                    row_focus.focus();
                    store::open_tree_member(idx, line);
                }
            } else if let Some(idx) = file_idx {
                if event.clicks == 1 {
                    row_focus.focus();
                    if expandable {
                        store::toggle_dir(node_id.clone());
                    }
                    if tree_view::single_click_open() {
                        open_in_editor(idx);
                    } else {
                        store::preview_file(idx);
                    }
                } else {
                    open_in_editor(idx);
                }
            }
        })
        .style_when(move || tree_ops::cut(&cut_id), |s| s.opacity(0.55))
        .w_full()
        .min_w(px(0.0))
        .h(move || px(crate::theme::display::tree_row_height()))
        .pl(indent)
        .pr_2()
        .flex_row()
        .items_center()
        .justify_start()
        .gap_1()
        .rounded(px(4.))
        .bg(move || {
            if inactive_selection() {
                theme().accent
            } else {
                item_background(selected(), false)
            }
        })
        .hover(|s| s.bg(move || item_background(selected() && focused.get(), true)))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            when(
                move || is_dir || expandable,
                move || {
                    let id_rot = id_for_chevron.clone();
                    crate::plugins::tree_chevron(move || store::is_dir_collapsed(&id_rot))
                },
            )
            .otherwise(|| view().w(px(14.0)).h(px(14.0))),
        )
        .child(if folder_header {
            lucide_icon(Lucide::FolderRoot, 15., || color(theme().ring)).into_element()
        } else if let Some(spec) = semantic_icon {
            lucide_icon(spec.glyph, 15., move || color(spec.tone.color())).into_element()
        } else {
            file_icon.into_element()
        })
        .child(
            text(name)
                .style_when(
                    move || tree.errors.with(|paths| paths.contains(&error_path)),
                    |s| {
                        s.underline()
                            .text_decoration_wavy()
                            .text_decoration_color(|| theme().destructive)
                    },
                )
                .flex_shrink(if folder_header { 0. } else { 1. })
                .max_w(if folder_header {
                    relative(0.52)
                } else {
                    relative(1.)
                })
                .min_w(px(0.0))
                .font_weight(if folder_header {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_left()
                .truncate()
                .text_size(px(13.5))
                .line_height(LineHeight::Normal)
                .text_color(move || {
                    if inactive_selection() {
                        theme().accent_foreground
                    } else if selected() {
                        theme().sidebar_primary_foreground
                    } else if let Some(tint) = deco()
                        .and_then(|d| (!d.color.is_empty()).then_some(d.color))
                        .and_then(|color| crate::plugins::project_view::hex_color(&color))
                    {
                        tint
                    } else {
                        file_idx
                            .and_then(store::git::status)
                            .or_else(|| {
                                (is_dir && !virtual_group)
                                    .then(|| store::git::path_status(&path))
                                    .flatten()
                            })
                            .map(crate::plugins::vcs::change_color)
                            .unwrap_or_else(|| theme().sidebar_foreground)
                    }
                }),
        )
        .child(when(
            move || deco().is_some_and(|d| !d.suffix.is_empty()),
            move || {
                text(move || SharedString::from(deco().map(|d| d.suffix).unwrap_or_default()))
                    .flex_shrink_0()
                    .text_size(px(10.5))
                    .line_height(LineHeight::Normal)
                    .text_color(|| theme().muted_foreground)
                    .test_id("tree-node-plugin-suffix")
            },
        ))
        .child(when(
            move || deco().is_some_and(|d| !d.badge.is_empty()),
            move || {
                text(move || SharedString::from(deco().map(|d| d.badge).unwrap_or_default()))
                    .flex_shrink_0()
                    .px(px(3.))
                    .rounded(px(3.))
                    .bg(|| theme().accent)
                    .text_size(px(10.))
                    .line_height(LineHeight::Normal)
                    .text_color(move || {
                        deco()
                            .and_then(|d| {
                                if !d.badge_color.is_empty() {
                                    Some(d.badge_color)
                                } else if !d.color.is_empty() {
                                    Some(d.color)
                                } else {
                                    None
                                }
                            })
                            .and_then(|color| crate::plugins::project_view::hex_color(&color))
                            .unwrap_or_else(|| theme().muted_foreground)
                    })
                    .test_id("tree-node-plugin-badge")
            },
        ));
    let row_btn = if let Some(kind) = module_kind {
        let label = tr(kind.i18n_key());
        let mut badge = view()
            .flex_row()
            .items_center()
            .gap_1()
            .flex_shrink_0()
            .test_id("tree-node-badge")
            .child(
                text(tr("explorer.module_badge"))
                    .text_size(px(10.))
                    .line_height(LineHeight::Normal)
                    .text_color(|| theme().muted_foreground),
            )
            .child(
                text(label)
                    .text_size(px(10.))
                    .line_height(LineHeight::Normal)
                    .text_color(move || {
                        if module_unloaded {
                            theme().muted_foreground
                        } else {
                            module_icon(kind, false).tone.color()
                        }
                    }),
            );
        if module_unloaded {
            badge = badge.child(
                text(tr("explorer.unloaded_badge"))
                    .text_size(px(10.))
                    .line_height(LineHeight::Normal)
                    .text_color(|| theme().muted_foreground),
            );
        }
        row_btn.child(badge)
    } else if let Some(role) = directory_role {
        row_btn.child(
            text(tr(role.i18n_key()))
                .flex_shrink_0()
                .text_size(px(10.))
                .line_height(LineHeight::Normal)
                .text_color(|| theme().muted_foreground)
                .test_id("tree-node-role"),
        )
    } else {
        row_btn
    };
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

    let row_btn = if tree_view::external(&snapshot.id) {
        row_btn
    } else if folder_header {
        drop_target(row_btn, snapshot.id.clone())
    } else {
        let source = snapshot.id.clone();
        let button = row_btn.drag_value(DragValue::new(TreeDrag(source)));
        if is_dir {
            drop_target(button, snapshot.id.clone())
        } else {
            button
        }
    };
    let menu_node = snapshot.clone();
    let menu = if snapshot.id == "/scratches" {
        with_context_menu(row_btn, scratch_group_menu()).into_element()
    } else if let Some(file) = scratch_file {
        with_context_menu(
            row_btn,
            scratch_file_menu(file.name.clone(), file.path.clone()),
        )
        .into_element()
    } else if virtual_group {
        // Consume the context click here so it cannot open the tree's blank
        // area menu and accidentally operate on the workspace root.
        row_btn
            .on_context_menu(move |_: &ContextMenuEvent| {
                tree_ops::select(&menu_node.id, false, false);
                row_focus.focus();
            })
            .into_element()
    } else {
        with_context_menu(
            row_btn,
            [dynamic(move || untracked(|| menu_items(menu_node.clone())))],
        )
        .into_element()
    };
    let edit_id = snapshot.id.clone();
    let renaming = computed(move || {
        tree_ops::editing(&edit_id) || (file_idx.is_some() && file_idx == store::rename_target())
    });
    let renaming = move || renaming.get();
    let delete_id = snapshot.id.clone();
    let label = delete_id.clone();
    let id = snapshot.id;
    view()
        .flex_col()
        .px_1p5()
        .w_full()
        .min_w(px(0.))
        .element_ref(&anchor)
        .child(when(
            move || store::deleting_entry(&delete_id),
            move || crate::modals::entry::delete(anchor, &label),
        ))
        .child(
            view()
                .h(move || {
                    px(if renaming() {
                        0.
                    } else {
                        crate::theme::display::tree_row_height()
                    })
                })
                .overflow_hidden()
                .child(menu),
        )
        .child(when(renaming, move || {
            crate::modals::entry::field(snapshot.depth, true)
        }))
        .child(when(
            move || is_dir && store::creating_in(&id),
            move || crate::modals::entry::field(snapshot.depth + 1, false),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_menu_eligibility_matches_convertible_formats_and_directories() {
        assert!(media_convert_eligible(
            std::path::Path::new("/Project/media/icon.png"),
            ImageConvertFormat::WebP
        ));
        assert!(!media_convert_eligible(
            std::path::Path::new("/Project/media/icon.png"),
            ImageConvertFormat::Png
        ));
        assert!(media_convert_eligible(
            std::path::Path::new("/Project/media/icon.webp"),
            ImageConvertFormat::Png
        ));
        assert!(media_convert_eligible(
            std::path::Path::new("/Project/resources/base/media"),
            ImageConvertFormat::WebP
        ));
        assert!(media_convert_eligible(
            std::path::Path::new("/Project/resources/base/media"),
            ImageConvertFormat::Png
        ));
        assert!(!media_convert_eligible(
            std::path::Path::new("/Project/resources/base/element"),
            ImageConvertFormat::WebP
        ));
        assert!(!media_convert_eligible(
            std::path::Path::new("/Project/media/icon.svg"),
            ImageConvertFormat::WebP
        ));
    }

    struct ProjectTreeIconPlugins(std::sync::Arc<open_deveco_core::plugin::Catalog>);

    impl open_deveco_core::plugin::PluginService for ProjectTreeIconPlugins {
        fn catalog(&self) -> std::sync::Arc<open_deveco_core::plugin::Catalog> {
            self.0.clone()
        }
    }

    struct RestoreProjectTreeIcons(open_deveco_core::AppServices);

    impl Drop for RestoreProjectTreeIcons {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    #[component]
    fn ProjectTreeZedIconsHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::theme::choose_icon_theme(false, Some("tree.light".into()));
        store::seed_sample_workspace_tree();
        view()
            .w(px(320.0))
            .h(px(640.0))
            .child(left_explorer_panel())
    }

    #[test]
    fn project_tree_renders_zed_icon_theme_chevron_directory_and_file_icons_light_and_dark()
    -> Result<(), String> {
        use open_deveco_core::plugin::{
            Catalog, DirectoryIconSet, FileIconEntry, IconTheme, ThemeAppearance,
        };
        use std::{collections::BTreeMap, sync::Arc};

        let old = crate::services::app_services();
        let _restore = RestoreProjectTreeIcons(old.clone());
        let light_svg: Arc<[u8]> = Arc::from(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16" fill="#2288ff"/></svg>"##
                .as_slice(),
        );
        let dark_svg: Arc<[u8]> = Arc::from(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="7" fill="#ffcc44"/></svg>"##
                .as_slice(),
        );
        let catalog = Arc::new(Catalog {
            generation: 1,
            icon_themes: vec![
                IconTheme {
                    id: "tree.light".into(),
                    plugin_id: "tree-icons".into(),
                    family: "Tree Icons".into(),
                    name: "Tree Light".into(),
                    appearance: Some(ThemeAppearance::Light),
                    directory_icons: DirectoryIconSet {
                        collapsed: Some("icons/dir-closed.svg".into()),
                        expanded: Some("icons/dir-open.svg".into()),
                    },
                    named_directory_icons: BTreeMap::from([(
                        "src".into(),
                        DirectoryIconSet {
                            collapsed: Some("icons/src-closed.svg".into()),
                            expanded: Some("icons/src-open.svg".into()),
                        },
                    )]),
                    chevron_icons: DirectoryIconSet {
                        collapsed: Some("icons/chev-right.svg".into()),
                        expanded: Some("icons/chev-down.svg".into()),
                    },
                    file_stems: BTreeMap::from([("README.md".into(), "readme".into())]),
                    file_suffixes: BTreeMap::from([("ets".into(), "ets".into())]),
                    file_icons: BTreeMap::from([
                        (
                            "readme".into(),
                            FileIconEntry {
                                path: "icons/readme.svg".into(),
                            },
                        ),
                        (
                            "ets".into(),
                            FileIconEntry {
                                path: "icons/ets.svg".into(),
                            },
                        ),
                    ]),
                    assets: BTreeMap::from([
                        ("icons/dir-closed.svg".into(), light_svg.clone()),
                        ("icons/dir-open.svg".into(), light_svg.clone()),
                        ("icons/src-closed.svg".into(), light_svg.clone()),
                        ("icons/src-open.svg".into(), light_svg.clone()),
                        ("icons/chev-right.svg".into(), light_svg.clone()),
                        ("icons/chev-down.svg".into(), light_svg.clone()),
                        ("icons/readme.svg".into(), light_svg.clone()),
                        ("icons/ets.svg".into(), light_svg),
                    ]),
                },
                IconTheme {
                    id: "tree.dark".into(),
                    plugin_id: "tree-icons".into(),
                    family: "Tree Icons".into(),
                    name: "Tree Dark".into(),
                    appearance: Some(ThemeAppearance::Dark),
                    directory_icons: DirectoryIconSet {
                        collapsed: Some("icons/dark-dir-closed.svg".into()),
                        expanded: Some("icons/dark-dir-open.svg".into()),
                    },
                    named_directory_icons: BTreeMap::from([(
                        "src".into(),
                        DirectoryIconSet {
                            collapsed: Some("icons/dark-src-closed.svg".into()),
                            expanded: Some("icons/dark-src-open.svg".into()),
                        },
                    )]),
                    chevron_icons: DirectoryIconSet {
                        collapsed: Some("icons/dark-chev-right.svg".into()),
                        expanded: Some("icons/dark-chev-down.svg".into()),
                    },
                    file_stems: BTreeMap::from([("README.md".into(), "readme".into())]),
                    file_suffixes: BTreeMap::from([("ets".into(), "ets".into())]),
                    file_icons: BTreeMap::from([
                        (
                            "readme".into(),
                            FileIconEntry {
                                path: "icons/dark-readme.svg".into(),
                            },
                        ),
                        (
                            "ets".into(),
                            FileIconEntry {
                                path: "icons/dark-ets.svg".into(),
                            },
                        ),
                    ]),
                    assets: BTreeMap::from([
                        ("icons/dark-dir-closed.svg".into(), dark_svg.clone()),
                        ("icons/dark-dir-open.svg".into(), dark_svg.clone()),
                        ("icons/dark-src-closed.svg".into(), dark_svg.clone()),
                        ("icons/dark-src-open.svg".into(), dark_svg.clone()),
                        ("icons/dark-chev-right.svg".into(), dark_svg.clone()),
                        ("icons/dark-chev-down.svg".into(), dark_svg.clone()),
                        ("icons/dark-readme.svg".into(), dark_svg.clone()),
                        ("icons/dark-ets.svg".into(), dark_svg),
                    ]),
                },
            ],
            ..Default::default()
        });
        crate::services::set_app_services(open_deveco_core::AppServices {
            plugins: Arc::new(ProjectTreeIconPlugins(catalog)),
            ..old
        });

        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ProjectTreeZedIconsHarness,
        >());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.color_scheme = nsh_core::platform::ColorScheme::Light;
        cfg.viewport = nsh_engine::Size::new(px(360.0), px(640.0));
        let mut app = nsh_testing::Headless::start(cfg).expect("project tree headless");

        for expected in [
            "id:zed-icon:icons/chev-down.svg",
            "id:zed-icon:icons/src-open.svg",
            "id:zed-icon:icons/dir-open.svg",
            "id:zed-icon:icons/readme.svg",
            "id:zed-icon:icons/ets.svg",
        ] {
            app.wait_for(expected)?;
        }

        app.set_environment("dark", |env| {
            env.color_scheme = nsh_core::platform::ColorScheme::Dark;
        })?;
        for expected in [
            "id:zed-icon:icons/dark-chev-down.svg",
            "id:zed-icon:icons/dark-src-open.svg",
            "id:zed-icon:icons/dark-readme.svg",
            "id:zed-icon:icons/dark-ets.svg",
        ] {
            app.wait_for(expected)?;
        }
        Ok(())
    }
}
