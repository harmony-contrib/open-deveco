use std::path::{Path, PathBuf};

use nsh_core::file_dialog::OpenDialog;
use open_deveco_core::*;

use crate::services::app_services;

use super::*;

pub fn current_screen() -> AppScreen {
    state().with(|s| s.screen)
}

pub fn window_title() -> String {
    state().with(|s| match s.screen {
        AppScreen::Welcome => nsh_core::t!("app.welcome_title"),
        AppScreen::Workspace => format!(
            "Open-DevEco — {} ({})",
            s.project.name,
            s.project.root.display()
        ),
    })
}

pub fn welcome_tab() -> WelcomeTab {
    state().with(|s| s.welcome_tab)
}

pub fn set_welcome_tab(tab: WelcomeTab) {
    state().update(|s| {
        s.welcome_tab = tab;
        s.welcome_notice = None;
    });
}

pub fn search_query() -> String {
    state().with(|s| s.search_query.clone())
}

pub fn set_search_query(query: String) {
    state().update(|s| s.search_query = query);
}

pub fn filtered_recent_projects() -> Vec<RecentProject> {
    state().with(|s| {
        let q = s.search_query.trim().to_lowercase();
        if q.is_empty() {
            s.recent_projects.clone()
        } else {
            s.recent_projects
                .iter()
                .filter(|p| {
                    p.name.to_lowercase().contains(&q) || p.path.to_lowercase().contains(&q)
                })
                .cloned()
                .collect()
        }
    })
}

pub fn welcome_notice() -> Option<SharedString> {
    state().with(|s| s.welcome_notice.clone())
}

/// 打开/导入本地鸿蒙项目目录，写入 SQLite 数据库并加载该目录真实文件树。
pub fn open_project_dialog() {
    spawn(async move {
        let picked = pick_paths(
            OpenDialog::folders()
                .multiple(true)
                .title(nsh_core::t!("menu.open_project")),
        )
        .await;

        match picked {
            Ok(Some(paths)) => {
                open_folders(paths);
            }
            Ok(None) => {}
            Err(err) => {
                state().update(|s| {
                    s.welcome_notice =
                        Some(format!("{}: {err}", nsh_core::t!("status.err_open_dialog")).into());
                });
            }
        }
    });
}

/// 打开新建工程多模板向导弹窗。
pub fn create_project_stub() {
    open_new_project_modal();
}

/// 识别并持久化项目到 SQLite，同时从磁盘扫描该路径下的真实文件树。
pub fn import_and_open_project(folder: PathBuf) {
    open_folders(vec![folder]);
}

pub(crate) fn workspace_folders() -> Vec<PathBuf> {
    state().with(|s| {
        if s.folders.is_empty() {
            vec![s.project.root.clone()]
        } else {
            s.folders.clone()
        }
    })
}

pub(crate) fn attach_folders() {
    let mut folders = workspace_folders();
    spawn(async move {
        match pick_paths(
            OpenDialog::folders()
                .multiple(true)
                .title(nsh_core::t!("vcs.attach")),
        )
        .await
        {
            Ok(Some(paths)) if folders == workspace_folders() => {
                if let Err(e) = extend_roots(&mut folders, paths)
                    .and_then(|_| app_services().project.watch_folders(&folders))
                {
                    set_status_custom(e.to_string());
                    return;
                }
                state().update(|s| s.folders = folders);
                refresh_workspace_tree();
            }
            Err(e) => set_status_custom(e.to_string()),
            _ => {}
        }
    });
}

fn extend_roots(roots: &mut Vec<PathBuf>, paths: Vec<PathBuf>) -> CoreResult<()> {
    for path in paths {
        let next = app_services().project.detect_project(&path)?.root;
        if !roots.iter().any(|r| next.starts_with(r)) {
            roots.push(next);
        }
    }
    Ok(())
}

fn open_folders(paths: Vec<PathBuf>) {
    let Some((folder, rest)) = paths.split_first() else {
        return;
    };
    let services = app_services();
    let project = match services.project.detect_project(folder) {
        Ok(info) => info,
        Err(err) => {
            state().update(|s| {
                s.welcome_notice =
                    Some(format!("{}: {err}", nsh_core::t!("status.err_open_project")).into());
            });
            return;
        }
    };

    let db_err = services.project.save_recent_project(&project).err();
    let mut folders = vec![project.root.clone()];
    let scanned = extend_roots(&mut folders, rest.to_vec()).and_then(|_| scan_folders(&folders));

    let (tree_nodes, mut files, collapsed_dirs) = match scanned {
        Ok(tree) => tree,
        Err(err) => {
            state().update(|s| {
                s.welcome_notice =
                    Some(format!("{}: {err}", nsh_core::t!("status.err_scan_project")).into());
            });
            return;
        }
    };

    let toolchain = state().with(|s| s.toolchain.clone());
    release_workspace_documents(&services);
    crate::plugins::vcs::reset_workspace();
    services.plugins.set_workspace(Some(&project.root));
    services
        .plugins
        .set_project(&project.root, Some((&project).into()));
    crate::plugins::workspace_changed();
    services.lsp.configure_workspace(&project.root, &toolchain);
    let initial_file_idx = pick_initial_file_index(&files);
    let mut open_tabs = Vec::new();
    let mut active_file_index = None;
    let mut initial_log = format!(
        "[project] Opened {} ({} entries)",
        project.root.display(),
        tree_nodes.len()
    );

    if let Some(idx) = initial_file_idx
        && let Some(entry) = files.get_mut(idx)
    {
        match services.project.read_project_file(&entry.full_path) {
            Ok(text) => {
                let _ = services
                    .lsp
                    .open_document(&entry.full_path, entry.language, &text);
                entry.content = Some(text.into());
                open_tabs.push(idx);
                active_file_index = Some(idx);
            }
            Err(err) => {
                initial_log = format!("[project] Failed to read {}: {err}", entry.path);
            }
        }
    }

    let recent_projects = match services.project.list_recent_projects() {
        Ok(records) => records.into_iter().map(record_to_recent).collect(),
        Err(_) => Vec::new(),
    };

    let module_label: SharedString = project
        .modules
        .first()
        .map(|m| {
            let target = m.targets.first().map(String::as_str).unwrap_or("default");
            format!("{} | {}", m.name, target)
        })
        .unwrap_or_else(|| "entry | default".to_owned())
        .into();

    let resources = services
        .project
        .index_resources(&project.root)
        .unwrap_or_default();
    services.lsp.update_resource_index(resources.clone());
    let watch_err = services.project.watch_folders(&folders).err();
    let ohpm_modules = services
        .project
        .list_ohpm_modules(&project.root)
        .unwrap_or_default();
    super::git::reset();
    if current_project_root() != project.root {
        terminal::reset();
    }

    let root_display = project.root.display().to_string();

    state().update(|s| {
        if !recent_projects.is_empty() {
            s.recent_projects = recent_projects;
        }
        if s.active_right_tab == RightPanelTab::Previewer
            && (s.screen == AppScreen::Welcome || s.project.root != project.root)
        {
            s.show_right_panel = false;
        }
        s.maximized_bottom_tab = None;
        s.project = project;
        s.tree_nodes = tree_nodes;
        s.collapsed_dirs = collapsed_dirs;
        s.files = files;
        s.open_tabs = open_tabs;
        s.active_file_index = active_file_index;
        s.split_mode = None;
        s.split_file_index = None;
        s.rename_target = None;
        s.rename_draft.clear();
        s.rename_error = None;
        s.resources = resources;
        s.pending_jump = None;
        refresh_active_lsp_analysis(&services, s);
        s.ohpm_modules = ohpm_modules;
        s.ohpm_selected_module = 0;
        s.ohpm_notice = None;
        s.ohpm_auto_loaded_root = None;
        s.folders = folders;
        s.git_branch = None;
        if s.active_left_tab == LeftToolTab::Git {
            s.active_left_tab = LeftToolTab::Project;
        }
        if s.active_bottom_tab == BottomTab::Git {
            s.active_bottom_tab = BottomTab::BuildOutput;
        }
        s.editor_cursor_line = 1;
        s.editor_cursor_col = 1;
        s.show_new_project_modal = false;
        s.show_clone_repo_modal = false;
        s.local_history_modal = None;
        s.preview_revision = s.preview_revision.wrapping_add(1);
        s.show_new_entry_modal = false;
        s.delete_target_rel = None;
        s.selected_module = module_label;
        s.screen = AppScreen::Workspace;
        s.welcome_notice = db_err
            .as_ref()
            .map(|e| format!("{}: {e}", nsh_core::t!("status.err_sqlite_warn")).into());
        s.status_message = StatusText::Custom(
            format!("{}{root_display}", nsh_core::t!("status.loaded_project")).into(),
        );
        push_log(s, initial_log);
        push_log(
            s,
            format!("[resource] Indexed {} resource entry(s)", s.resources.len()),
        );
        if let Some(err) = watch_err {
            push_log(s, format!("[watch] Warning: {err}"));
        }
        if let Some(err) = db_err {
            push_log(s, format!("[sqlite] Warning: {err}"));
        } else {
            push_log(s, format!("[sqlite] Saved recent project: {root_display}"));
        }
    });
    super::lsp::update_plugin_inventory();
}

type FolderTree = (Vec<ProjectTreeNode>, Vec<FileEntry>, Vec<SharedString>);

/// Tree IDs are namespaced independently of disk paths. Identical folder
/// names and files in sibling repositories must not alias one another.
fn scan_folders(roots: &[PathBuf]) -> CoreResult<FolderTree> {
    let mut tree = Vec::new();
    let mut files = Vec::new();
    let mut collapsed = Vec::new();
    for (slot, root) in roots.iter().enumerate() {
        let mut items = app_services().project.list_project_files(root)?;
        items.retain(|item| {
            !roots[..slot]
                .iter()
                .any(|prior| root.join(&item.relative_path).starts_with(prior))
        });
        let (nodes, mut entries, hidden) = build_tree_and_files(root, items);
        if roots.len() == 1 {
            return Ok((nodes, entries, hidden));
        }
        let id = SharedString::from(slot.to_string());
        let name = root.file_name().unwrap_or_default();
        let label = if roots.iter().filter(|r| r.file_name() == Some(name)).count() > 1 {
            root.display().to_string()
        } else {
            name.to_string_lossy().into_owned()
        };
        tree.push(ProjectTreeNode {
            id: id.clone(),
            name: label.into(),
            parent_id: None,
            depth: 0,
            is_dir: true,
            file_index: None,
            language: None,
        });
        for mut node in nodes {
            node.id = format!("{slot}/{}", node.id).into();
            node.parent_id = Some(
                node.parent_id
                    .map_or_else(|| id.clone(), |p| format!("{slot}/{p}").into()),
            );
            node.depth += 1;
            node.file_index = node.file_index.map(|i| i + files.len());
            tree.push(node);
        }
        if slot != 0 {
            for file in &mut entries {
                file.path = file.full_path.to_string_lossy().replace('\\', "/").into();
            }
        }
        files.extend(entries);
        collapsed.extend(
            hidden
                .into_iter()
                .map(|path| SharedString::from(format!("{slot}/{path}"))),
        );
    }
    Ok((tree, files, collapsed))
}

fn tree_target(id: &str) -> Option<(PathBuf, PathBuf)> {
    let roots = workspace_folders();
    if roots.len() == 1 {
        return Some((roots[0].clone(), id.into()));
    }
    let (slot, path) = id.split_once('/')?;
    Some((roots.get(slot.parse::<usize>().ok()?)?.clone(), path.into()))
}

pub(crate) fn folder_header(id: &str) -> bool {
    workspace_folders().len() > 1 && !id.contains('/')
}

pub(super) fn build_tree_and_files(
    root: &Path,
    items: Vec<ProjectTreeItem>,
) -> (Vec<ProjectTreeNode>, Vec<FileEntry>, Vec<SharedString>) {
    let mut tree_nodes = Vec::with_capacity(items.len());
    let mut files = Vec::new();
    let mut collapsed_dirs = Vec::new();

    let catalog = app_services().plugins.catalog();
    for item in items {
        let node_id: SharedString = item.relative_path.clone().into();
        if item.is_dir {
            // 默认展开最上两层目录，深层目录折叠以保持工程树清晰
            if item.depth >= 2 {
                collapsed_dirs.push(node_id.clone());
            }
            tree_nodes.push(ProjectTreeNode {
                id: node_id,
                name: item.name.into(),
                parent_id: item.parent_relative_path.map(Into::into),
                depth: item.depth,
                is_dir: true,
                file_index: None,
                language: None,
            });
        } else {
            let file_idx = files.len();
            let full_path = root.join(&item.relative_path);
            let lang = LanguageId::from_path(&full_path, &catalog);
            files.push(FileEntry {
                full_path,
                path: item.relative_path.into(),
                display_name: item.name.clone().into(),
                language: lang,
                content: None,
                dirty: false,
                pinned: false,
            });
            tree_nodes.push(ProjectTreeNode {
                id: node_id,
                name: item.name.into(),
                parent_id: item.parent_relative_path.map(Into::into),
                depth: item.depth,
                is_dir: false,
                file_index: Some(file_idx),
                language: (lang != LanguageId::PlainText).then_some(lang),
            });
        }
    }

    (tree_nodes, files, collapsed_dirs)
}

pub(super) fn pick_initial_file_index(files: &[FileEntry]) -> Option<usize> {
    let priorities = [
        "Index.ets",
        "EntryAbility.ets",
        "build-profile.json5",
        "oh-package.json5",
        "module.json5",
        "Cargo.toml",
        "README.md",
    ];
    for target in priorities {
        if let Some(pos) = files.iter().position(|f| f.display_name.as_str() == target) {
            return Some(pos);
        }
    }
    files
        .iter()
        .position(|f| {
            matches!(
                f.language,
                LanguageId::ArkTs | LanguageId::Json5 | LanguageId::TypeScript
            )
        })
        .or_else(|| (!files.is_empty()).then_some(0))
}

pub fn open_recent_project(path: &str) {
    import_and_open_project(PathBuf::from(path));
}

pub fn clone_repo_stub() {
    open_clone_repo_modal();
}

pub fn remove_recent_project(path: &str) {
    let services = app_services();
    let _ = services.project.remove_recent_project(Path::new(path));
    state().update(|s| {
        s.recent_projects.retain(|p| p.path.as_str() != path);
    });
}

pub fn current_project_root() -> PathBuf {
    state().with(|s| s.project.root.clone())
}

pub fn git_branch() -> Option<String> {
    state().with(|s| s.git_branch.clone())
}

pub fn show_new_project_modal() -> bool {
    state().with(|s| s.show_new_project_modal)
}

pub fn open_new_project_modal() {
    state().update(|s| s.show_new_project_modal = true);
}

pub fn close_new_project_modal() {
    state().update(|s| s.show_new_project_modal = false);
}

pub fn show_clone_repo_modal() -> bool {
    state().with(|s| s.show_clone_repo_modal)
}

pub fn open_clone_repo_modal() {
    state().update(|s| s.show_clone_repo_modal = true);
}

pub fn close_clone_repo_modal() {
    state().update(|s| s.show_clone_repo_modal = false);
}

fn release_workspace_documents(services: &AppServices) {
    super::requests::cancel_all();
    state().update(|s| {
        if s.screen != AppScreen::Workspace {
            return;
        }
        for file in s.open_tabs.iter().filter_map(|&i| s.files.get(i)) {
            if let Err(err) = services.lsp.close_document(&file.full_path) {
                log::warn!("LSP close: {err}");
            }
        }
        services
            .lsp
            .set_workspace_files(&s.project.root, Vec::new());
        s.refactoring = None;
        s.plugin_preview = None;
        s.show_rename_symbol_modal = false;
        s.plugin_undo = None;
        s.workspace_symbol_query.clear();
        s.workspace_symbol_results.clear();
        s.show_workspace_symbol_modal = false;
        s.outline.clear();
        s.diagnostics.clear();
        s.folding_ranges.clear();
        s.signature_help = None;
        s.code_actions.clear();
        s.show_code_actions_modal = false;
        s.reference_results.clear();
    });
}

pub fn back_to_welcome() {
    let services = app_services();
    release_workspace_documents(&services);
    if let Err(error) = services.lsp.shutdown() {
        log::warn!("LSP shutdown: {error}");
    }
    services.plugins.set_workspace(None);
    crate::plugins::workspace_changed();
    state().update(|s| {
        s.screen = AppScreen::Welcome;
    });
}

pub fn backend_diagnostics() -> Vec<(&'static str, SharedString)> {
    let services = app_services();
    vec![
        ("diag.lsp", services.lsp.name().into()),
        ("diag.project", services.project.name().into()),
        ("diag.build", services.build.name().into()),
        ("diag.device", services.device.name().into()),
        ("diag.dap", services.dap.name().into()),
        ("diag.preview", services.preview.name().into()),
        ("diag.profiler", services.profiler.name().into()),
        ("diag.terminal", services.terminal.name().into()),
    ]
}

pub fn visible_tree_nodes() -> Vec<ProjectTreeNode> {
    state().with(|s| {
        s.tree_nodes
            .iter()
            .filter(|node| is_node_visible(node, &s.collapsed_dirs, &s.tree_nodes))
            .cloned()
            .collect()
    })
}

pub(super) fn is_node_visible(
    node: &ProjectTreeNode,
    collapsed: &[SharedString],
    all: &[ProjectTreeNode],
) -> bool {
    let mut current_parent = node.parent_id.as_ref();
    while let Some(pid) = current_parent {
        if collapsed.iter().any(|c| c == pid) {
            return false;
        }
        current_parent = all
            .iter()
            .find(|n| &n.id == pid)
            .and_then(|n| n.parent_id.as_ref());
    }
    true
}

pub fn is_dir_collapsed(dir_id: &SharedString) -> bool {
    state().with(|s| s.collapsed_dirs.iter().any(|d| d == dir_id))
}

pub fn toggle_dir(dir_id: SharedString) {
    state().update(|s| {
        if let Some(pos) = s.collapsed_dirs.iter().position(|d| d == &dir_id) {
            s.collapsed_dirs.remove(pos);
        } else {
            s.collapsed_dirs.push(dir_id);
        }
    });
}

pub fn collapse_all_dirs() {
    state().update(|s| {
        s.collapsed_dirs = s
            .tree_nodes
            .iter()
            .filter(|n| n.is_dir)
            .map(|n| n.id.clone())
            .collect();
        s.status_message = StatusText::Key("status.collapsed_all");
    });
}

pub fn locate_active_file() {
    state().update(|s| {
        s.show_left_sidebar = true;
        s.active_left_tab = LeftToolTab::Project;
        let Some(idx) = s.active_file_index else {
            return;
        };
        let Some(node_idx) = s.tree_nodes.iter().position(|n| n.file_index == Some(idx)) else {
            return;
        };
        let mut parent = s.tree_nodes[node_idx].parent_id.clone();
        while let Some(pid) = parent {
            s.collapsed_dirs.retain(|d| d != &pid);
            parent = s
                .tree_nodes
                .iter()
                .find(|n| n.id == pid)
                .and_then(|n| n.parent_id.clone());
        }
        if let Some(file) = s.files.get(idx) {
            s.status_message = StatusText::Custom(
                format!("{}{}", nsh_core::t!("status.located_file"), file.path).into(),
            );
        }
    });
}

pub fn module_choices() -> Vec<SharedString> {
    state().with(|s| {
        let mut choices = Vec::new();
        for m in &s.project.modules {
            if m.targets.is_empty() {
                choices.push(format!("{} | default", m.name).into());
            } else {
                for t in &m.targets {
                    choices.push(format!("{} | {t}", m.name).into());
                }
            }
        }
        if choices.is_empty() {
            choices.push("entry | default".into());
        }
        choices
    })
}

pub fn select_module_choice(label: SharedString) {
    state().update(|s| {
        s.selected_module = label.clone();
        s.status_message = StatusText::Custom(
            format!("{}{}", nsh_core::t!("status.module_switched"), label).into(),
        );
    });
}

pub fn edit_run_configuration_stub() {
    state().update(|s| {
        s.show_bottom_panel = true;
        s.active_bottom_tab = BottomTab::BuildOutput;
        s.status_message = StatusText::Key("status.edit_config_stub");
        push_log(
            s,
            "[run] Edit configurations is reserved for a future release",
        );
    });
}

pub fn project_modules_summary() -> SharedString {
    state().with(|s| {
        if s.project.modules.is_empty() {
            return nsh_core::t!("status.no_modules_detected").into();
        }
        let sdk = s
            .project
            .modules
            .first()
            .and_then(|m| m.compile_sdk_version.as_deref())
            .unwrap_or("API ?");
        let names: Vec<String> = s
            .project
            .modules
            .iter()
            .map(|m| format!("{}({:?})", m.name, m.kind))
            .collect();
        format!("{} · SDK {}", names.join(", "), sdk).into()
    })
}

pub fn indexed_resources() -> Vec<ResourceEntry> {
    state().with(|s| s.resources.clone())
}

pub fn outline_symbols() -> Vec<OutlineSymbol> {
    state().with(|s| s.outline.clone())
}

pub fn open_resource_entry(entry: ResourceEntry) {
    let services = app_services();
    state().update(|s| {
        if let Some(idx) = s.files.iter().position(|f| f.full_path == entry.file_path) {
            if let Some(file) = s.files.get_mut(idx)
                && file.content.is_none()
                && let Ok(text) = services.project.read_project_file(&file.full_path)
            {
                file.content = Some(text.into());
            }
            if !s.open_tabs.contains(&idx) {
                s.open_tabs.push(idx);
            }
            s.active_file_index = Some(idx);
            s.status_message = StatusText::Custom(
                format!(
                    "{} ({}:{})",
                    entry.resource_expr, entry.qualifier, entry.line
                )
                .into(),
            );
        } else {
            s.status_message =
                StatusText::Custom(format!("{} -> {}", entry.resource_expr, entry.value).into());
        }
    });
}

pub fn poll_workspace_fs_changes() {
    let services = app_services();
    let git_changed = services.project.take_git_changed();
    if services.project.take_workspace_changed() {
        refresh_workspace_tree_inner("[watch] Refreshed workspace tree after disk change");
    } else if git_changed {
        super::git::rescan();
    }
}

pub fn refresh_workspace_tree() {
    refresh_workspace_tree_inner("[project] Workspace tree refreshed");
}

/// A normal watcher refresh preserves editor buffers. A user-confirmed
/// branch switch also reloads clean tabs from the new checkout.
pub(crate) fn refresh_after_branch_switch() {
    refresh_workspace_tree();
    let services = app_services();
    let project = services.project.clone();
    let root = current_project_root();
    let git_root = super::git::root();
    let previous = state().with(|s| {
        s.open_tabs
            .iter()
            .filter_map(|i| s.files.get(*i))
            .filter(|f| {
                !f.dirty
                    && super::git::locate(&f.full_path).is_some_and(|(root, _)| root == git_root)
            })
            .map(|f| (f.full_path.clone(), f.content.clone()))
            .collect::<std::collections::HashMap<_, _>>()
    });
    let paths = previous.keys().cloned().collect::<Vec<_>>();
    crate::plugins::background_task(
        move |_| {
            let mut loaded = Vec::new();
            for path in paths {
                match project.read_project_file(&path) {
                    Ok(text) => loaded.push((path, text)),
                    Err(err) => log::warn!("Failed to reload {}: {err}", path.display()),
                }
            }
            Ok(loaded)
        },
        move |result| {
            if root != current_project_root() || current_screen() != AppScreen::Workspace {
                return;
            }
            let loaded = match result {
                Ok(value) => value,
                Err(err) => {
                    set_status_custom(err);
                    return;
                }
            };
            state().update(|s| {
                for (path, text) in loaded {
                    if let Some((idx, file)) = s
                        .files
                        .iter_mut()
                        .enumerate()
                        .find(|(_, f)| f.full_path == path && !f.dirty)
                        && s.open_tabs.contains(&idx)
                        && previous.get(&path) == Some(&file.content)
                    {
                        if let Err(err) = services.lsp.change_document(&path, file.language, &text)
                        {
                            log::warn!("LSP checkout refresh failed: {err}");
                        }
                        file.content = Some(text.into());
                    }
                }
                s.plugin_undo = None;
                refresh_active_lsp_analysis(&services, s);
            });
        },
    );
}

pub(super) fn refresh_workspace_tree_inner(log_msg: &str) {
    super::git::rescan();
    super::tools::invalidate_coverage();
    let services = app_services();
    let log_owned = log_msg.to_owned();
    let root = state().with(|s| s.project.root.clone());
    let (tree_nodes, mut new_files, _) = match scan_folders(&workspace_folders()) {
        Ok(tree) => tree,
        Err(e) => {
            set_status_custom(e.to_string());
            return;
        }
    };
    let resources = services.project.index_resources(&root).unwrap_or_default();
    services.lsp.update_resource_index(resources.clone());

    state().update(|s| {
        // 保留已打开文件的脏缓冲、固定状态与标签顺序
        let old_by_path: Vec<FileEntry> = s.files.clone();
        let old_tabs: Vec<PathBuf> = s
            .open_tabs
            .iter()
            .filter_map(|&i| old_by_path.get(i).map(|f| f.full_path.clone()))
            .collect();
        let old_active = s
            .active_file_index
            .and_then(|i| old_by_path.get(i).map(|f| f.full_path.clone()));
        let old_split = s
            .split_file_index
            .and_then(|i| old_by_path.get(i).map(|f| f.full_path.clone()));

        for nf in &mut new_files {
            if let Some(prev) = old_by_path.iter().find(|o| o.full_path == nf.full_path) {
                if prev.dirty || old_tabs.contains(&nf.full_path) {
                    nf.content = prev.content.clone();
                }
                nf.dirty = prev.dirty;
                nf.pinned = prev.pinned;
            }
        }

        let mut next_tabs = Vec::new();
        for p in old_tabs {
            if let Some(pos) = new_files.iter().position(|f| f.full_path == p) {
                next_tabs.push(pos);
            } else if let Err(err) = services.lsp.close_document(&p) {
                log::warn!("LSP removed document: {err}");
            }
        }
        let next_active = old_active.and_then(|p| new_files.iter().position(|f| f.full_path == p));
        let next_split = old_split.and_then(|p| new_files.iter().position(|f| f.full_path == p));

        s.tree_nodes = tree_nodes;
        s.files = new_files;
        if s.plugin_undo
            .as_mut()
            .is_some_and(|undo| !undo.rebind(&s.files))
        {
            s.plugin_undo = None;
        }
        s.open_tabs = next_tabs;
        s.active_file_index = next_active;
        s.split_file_index = next_split;
        if s.split_file_index.is_none() {
            s.split_mode = None;
        }
        s.resources = resources;
        s.refactoring = None;
        s.plugin_preview = None;
        s.workspace_symbol_results.clear();
        s.reference_results.clear();
        push_log(s, log_owned);
    });
    super::lsp::update_plugin_inventory();
}

pub fn begin_new_entry(parent_rel: String, is_dir: bool) {
    state().update(|s| {
        s.show_new_entry_modal = true;
        s.new_entry_parent_dir = parent_rel;
        s.new_entry_is_dir = is_dir;
        s.new_entry_draft.clear();
        s.new_entry_error = None;
    });
}

pub fn show_new_entry_modal() -> bool {
    state().with(|s| s.show_new_entry_modal)
}

pub fn new_entry_is_dir() -> bool {
    state().with(|s| s.new_entry_is_dir)
}

pub fn new_entry_parent_dir() -> SharedString {
    state().with(|s| {
        if s.new_entry_parent_dir.is_empty() {
            nsh_core::t!("status.root_dir_label").into()
        } else {
            s.new_entry_parent_dir.clone().into()
        }
    })
}

pub fn new_entry_draft() -> String {
    state().with(|s| s.new_entry_draft.clone())
}

pub fn new_entry_error() -> Option<SharedString> {
    state().with(|s| s.new_entry_error.clone())
}

pub fn set_new_entry_draft(next: String) {
    state().update(|s| {
        s.new_entry_draft = next;
        s.new_entry_error = None;
    });
}

pub fn cancel_new_entry() {
    state().update(|s| {
        s.show_new_entry_modal = false;
        s.new_entry_draft.clear();
        s.new_entry_error = None;
    });
}

pub fn commit_new_entry() {
    let services = app_services();
    let (root, parent, name, is_dir) = state().with(|s| {
        (
            s.project.root.clone(),
            s.new_entry_parent_dir.clone(),
            s.new_entry_draft.trim().to_owned(),
            s.new_entry_is_dir,
        )
    });
    if name.is_empty() || name == "." || name == ".." {
        state().update(|s| {
            s.new_entry_error = Some(nsh_core::t!("status.err_empty_name").into());
        });
        return;
    }
    let rel_str = if parent.is_empty() {
        name
    } else {
        format!("{parent}/{name}")
    };
    let (root, rel_path) = if parent.is_empty() {
        (root, PathBuf::from(&rel_str))
    } else {
        let Some(target) = tree_target(&rel_str) else {
            return;
        };
        target
    };
    if let Err(err) = services
        .project
        .create_project_entry(&root, &rel_path, is_dir)
    {
        state().update(|s| {
            s.new_entry_error =
                Some(format!("{}: {err}", nsh_core::t!("status.err_create_failed")).into());
        });
        return;
    }
    state().update(|s| {
        s.show_new_entry_modal = false;
        s.new_entry_draft.clear();
        s.new_entry_error = None;
        if !parent.is_empty() {
            let p_id: SharedString = parent.into();
            s.collapsed_dirs.retain(|d| d != &p_id);
        }
    });
    refresh_workspace_tree_inner("[fs] Created entry");
    if !is_dir {
        let idx = state().with(|s| {
            s.files
                .iter()
                .position(|f| f.full_path == root.join(&rel_path))
        });
        if let Some(i) = idx {
            select_file(i);
        }
    }
}

pub fn begin_delete_entry(rel_path: String) {
    state().update(|s| {
        s.delete_target_rel = Some(rel_path);
    });
}

pub fn delete_target_rel() -> Option<SharedString> {
    state().with(|s| s.delete_target_rel.clone().map(Into::into))
}

pub fn cancel_delete_entry() {
    state().update(|s| s.delete_target_rel = None);
}

pub fn commit_delete_entry() {
    let services = app_services();
    let target = state().with(|s| s.delete_target_rel.clone());
    let Some(rel) = target else {
        return;
    };
    let Some((root, path)) = tree_target(&rel) else {
        return;
    };
    match services.project.delete_project_entry(&root, &path) {
        Ok(()) => {
            state().update(|s| {
                s.delete_target_rel = None;
                s.status_message = StatusText::Custom(
                    format!("{}{rel}", nsh_core::t!("status.deleted_entry")).into(),
                );
            });
            refresh_workspace_tree_inner(&format!("[fs] Deleted {rel}"));
        }
        Err(err) => {
            state().update(|s| {
                s.delete_target_rel = None;
                s.status_message = StatusText::Custom(
                    format!("{}: {err}", nsh_core::t!("status.delete_failed")).into(),
                );
                push_log(s, format!("[fs] Delete failed {rel}: {err}"));
            });
        }
    }
}
