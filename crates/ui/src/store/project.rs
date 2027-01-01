use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use nsh_core::file_dialog::OpenDialog;
use open_deveco_core::*;

use crate::services::app_services;

use super::*;
#[cfg(test)]
mod load_tests;
mod templates;
pub(crate) use templates::{
    arkts_templates, begin_plugin_template, begin_template, create_arkts, file_templates,
    template_extension, valid_extension,
};

pub fn current_screen() -> AppScreen {
    state().with(|s| s.screen)
}

pub(crate) fn search_files() -> Vec<(String, PathBuf)> {
    state().with_untracked(|s| {
        s.files
            .iter()
            .map(|f| (f.path.to_string(), f.full_path.clone()))
            .collect()
    })
}

pub(crate) fn search_file_prefix(limit: usize) -> Vec<(String, PathBuf)> {
    state().with_untracked(|s| {
        s.files
            .iter()
            .take(limit)
            .map(|f| (f.path.to_string(), f.full_path.clone()))
            .collect()
    })
}

pub(crate) fn search_file_index(path: &Path) -> Option<usize> {
    state().with_untracked(|s| s.files.iter().position(|f| f.full_path == path))
}

pub(crate) fn request_search_files<T: Send + 'static>(
    run: impl FnOnce() -> Result<T, String> + Send + 'static,
    finish: impl FnOnce(Result<T, String>) + 'static,
) {
    super::requests::Query::SearchFiles.schedule(move |_, _| run(), finish);
}

pub(crate) fn cancel_search_files() {
    super::requests::Query::SearchFiles.cancel();
}

pub(crate) fn request_search_text(
    query: String,
    limit: usize,
    finish: impl FnOnce(Result<Vec<WorkspaceSearchMatch>, String>) + 'static,
) {
    let project = app_services().project;
    let root = state().with_untracked(|s| s.project.root.clone());
    // Share Find in Files' snapshot: unsaved editor buffers override disk
    // without writing files, so both entry points return identical matches.
    let buffers = search_buffers(&root);
    let options = WorkspaceSearchOptions {
        query,
        limit,
        ..Default::default()
    };
    let active_root = root.clone();
    super::requests::Query::SearchText.schedule(
        move |_, _| {
            project
                .search_workspace_buffers(&root, &options, &buffers)
                .map_err(|error| error.to_string())
        },
        move |result| {
            if current_project_root_untracked() == active_root {
                finish(result);
            }
        },
    );
}

pub(crate) fn cancel_search_text() {
    super::requests::Query::SearchText.cancel();
}

fn session_disk_baselines(s: &IdeState) -> Vec<(PathBuf, SharedString)> {
    s.open_tabs
        .iter()
        .filter_map(|&idx| {
            let entry = s.files.get(idx)?;
            if entry.dirty
                || !super::format::is_text(&entry.full_path)
                || analysis::is_package(&entry.full_path)
            {
                return None;
            }
            let text = entry.content.as_ref()?;
            Some((entry.full_path.clone(), text.clone()))
        })
        .collect()
}

fn display_project_name(project: &ProjectInfo) -> String {
    if let Some(folder) = project.root.file_name().and_then(|n| n.to_str())
        && !folder.is_empty()
        && folder.eq_ignore_ascii_case(&project.name)
    {
        return folder.to_owned();
    }
    project.name.clone()
}

pub fn project_name() -> SharedString {
    state().with(|s| display_project_name(&s.project).into())
}

pub fn window_title() -> String {
    state().with(|s| match s.screen {
        AppScreen::Welcome => nsh_core::t!("app.welcome_title"),
        AppScreen::Workspace => format!(
            "Open-DevEco — {}{} ({})",
            display_project_name(&s.project),
            if s.project.arkui_x.is_some() {
                " [ArkUI-X]"
            } else {
                ""
            },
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

#[derive(Default, Clone)]
struct Summaries(std::collections::HashMap<String, RecentSummary>);

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct RecentSummary {
    pub model: Option<ProjectModel>,
    pub branch: Option<String>,
    pub apis: Vec<(u32, Option<HealthStatus>)>,
}
impl RecentSummary {
    pub(crate) fn missing(&self) -> bool {
        self.apis.iter().any(|(_, installed)| {
            matches!(
                installed,
                Some(HealthStatus::Missing | HealthStatus::Incomplete)
            )
        })
    }
}

pub(crate) fn recent_for_diagnosis() -> Vec<RecentProject> {
    state().with(|s| s.recent_projects.clone())
}

pub(crate) fn recent_summary(path: &str) -> Option<RecentSummary> {
    crate::projects::local::<Summaries>().with(|s| s.0.get(path).cloned())
}

fn required_apis(
    products: &[ProductInfo],
    installed: Option<&[(u32, HealthStatus)]>,
) -> Vec<(u32, Option<HealthStatus>)> {
    let mut apis: Vec<_> = products
        .iter()
        .filter_map(|product| {
            let raw = product.compile_sdk_version.as_deref()?.trim();
            let api = ProjectSdkVersion::parse_api(raw.strip_prefix("API ").unwrap_or(raw))?;
            (api > 0).then(|| {
                (
                    api,
                    installed.map(|list| {
                        list.iter()
                            .find(|(n, _)| *n == api)
                            .map_or(HealthStatus::Missing, |(_, s)| *s)
                    }),
                )
            })
        })
        .collect();
    apis.sort_unstable_by_key(|(api, _)| *api);
    apis.dedup();
    apis
}

/// Read project metadata once per list or diagnosis, independent of search and row lifetime.
pub(crate) fn recent_templates() -> Signal<std::collections::HashMap<String, ProjectTemplateKind>> {
    let hints = signal(std::collections::HashMap::new());
    let paths = state().with_untracked(|s| {
        s.recent_projects
            .iter()
            .map(|p| p.path.to_string())
            .collect::<Vec<_>>()
    });
    if !paths.is_empty() {
        let project = app_services().project;
        let sdk = super::sdk::sdk_root_ready().then(super::sdk::sdk_root);
        let summaries = crate::projects::local::<Summaries>();
        let missing = crate::projects::local::<Missing>();
        spawn(async move {
            match blocking(move || {
                let installed = sdk.map(|dir| project.project_sdk_health(&dir));
                let mut icons = std::collections::HashMap::new();
                let mut reports = Summaries::default();
                let mut absent = std::collections::HashSet::new();
                for path in paths {
                    let root = Path::new(&path);
                    if !project.project_directory_exists(root) {
                        absent.insert(root.to_owned());
                        continue;
                    }
                    if let Some(hint) = project.project_template_hint(root) {
                        icons.insert(path.clone(), hint);
                    }
                    let Ok(info) = project.detect_project(root) else {
                        continue;
                    };
                    let summary = RecentSummary {
                        model: project.project_model(&info),
                        branch: project.git_branch(root).unwrap_or_else(|err| {
                            log::debug!("No branch available for recent project: {err}");
                            None
                        }),
                        apis: required_apis(&info.products, installed.as_deref()),
                    };
                    reports.0.insert(path, summary);
                }
                (icons, absent, reports)
            })
            .await
            {
                Ok((result, absent, reports)) => {
                    hints.set(result);
                    missing.set(Missing(absent));
                    summaries.set(reports);
                }
                Err(err) => log::warn!("Failed to load recent project details: {err}"),
            }
        });
    }
    hints
}

#[test]
fn recent_api_matrix_does_not_infer_sdk_from_os_or_minimum_version() {
    let products = ["6.0.1(21)", "API 21", "7.0.0", "20", "26.0.0", ""].map(|v| ProductInfo {
        compile_sdk_version: Some(v.into()),
        compatible_sdk_version: Some("18".into()),
        ..Default::default()
    });
    assert_eq!(
        required_apis(
            &products,
            Some(&[(21, HealthStatus::Passed), (26, HealthStatus::Incomplete)])
        ),
        [
            (20, Some(HealthStatus::Missing)),
            (21, Some(HealthStatus::Passed)),
            (26, Some(HealthStatus::Incomplete))
        ]
    );
    assert_eq!(
        required_apis(&products, None),
        [(20, None), (21, None), (26, None)]
    );
}

/// The project switcher and the system menu are independent of welcome search.
pub(crate) fn other_recent_projects() -> Vec<RecentProject> {
    state().with(|s| {
        s.recent_projects
            .iter()
            .filter(|p| {
                s.screen == AppScreen::Welcome || Path::new(p.path.as_str()) != s.project.root
            })
            .take(10)
            .cloned()
            .collect()
    })
}

pub fn filtered_recent_projects() -> Vec<RecentProject> {
    state().with(|s| {
        let q = s.search_query.trim().to_lowercase();
        if q.is_empty() {
            s.recent_projects.clone()
        } else {
            let prefs = crate::projects::settings();
            s.recent_projects
                .iter()
                .filter(|p| {
                    p.name.to_lowercase().contains(&q)
                        || p.path.to_lowercase().contains(&q)
                        || prefs
                            .groups
                            .get(Path::new(p.path.as_str()))
                            .is_some_and(|name| name.to_lowercase().contains(&q))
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
    if let Some(home) = app_services().project.project_directory() {
        crate::modals::folders::choose(home.to_owned(), None);
        return;
    }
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
                super::notices::picker_error(&err);
                state().update(|s| {
                    s.welcome_notice =
                        Some(format!("{}: {err}", nsh_core::t!("status.err_open_dialog")).into());
                });
            }
        }
    });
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
    let folders = workspace_folders();
    spawn(async move {
        match pick_paths(
            OpenDialog::folders()
                .multiple(true)
                .title(nsh_core::t!("vcs.attach")),
        )
        .await
        {
            Ok(Some(paths)) if folders == workspace_folders() => attach_paths(paths),
            Err(e) => set_status_custom(e.to_string()),
            _ => {}
        }
    });
}

pub(crate) fn attach_paths(paths: Vec<PathBuf>) {
    let mut folders = workspace_folders();
    let count = folders.len();
    if let Err(error) = extend_roots(&mut folders, paths) {
        set_status_custom(error.to_string());
        return;
    }
    if folders.len() == count {
        return;
    }
    if let Err(error) = app_services().project.watch_folders(&folders) {
        set_status_custom(error.to_string());
        return;
    }
    state().update(|s| s.folders = folders);
    refresh_workspace_tree();
}

fn extend_roots(roots: &mut Vec<PathBuf>, paths: Vec<PathBuf>) -> CoreResult<()> {
    extend_roots_with(app_services().project.as_ref(), roots, paths)
}

fn extend_roots_with(
    project: &dyn ProjectService,
    roots: &mut Vec<PathBuf>,
    paths: Vec<PathBuf>,
) -> CoreResult<()> {
    for path in paths {
        let next = project.detect_project(&path)?.root;
        if !roots.iter().any(|r| next.starts_with(r)) {
            roots.push(next);
        }
    }
    Ok(())
}

fn open_folders(paths: Vec<PathBuf>) {
    crate::projects::request(paths)
}

#[allow(dead_code)]
pub(crate) fn open_here(paths: Vec<PathBuf>) {
    open_here_with_options(paths, OpenOptions::default());
}

/// Project open decision carried through the asynchronous and synchronous
/// loaders. Trust decisions are made before entering either loader.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct OpenOptions {
    pub safe_mode: bool,
    pub initial_sync: bool,
}

pub(crate) fn open_here_with_options(paths: Vec<PathBuf>, options: OpenOptions) {
    let Some((folder, rest)) = paths.split_first() else {
        return;
    };
    pending_documents().update(|p| {
        p.active = false;
        p.requests.clear();
    });
    invalidate_project_load();
    super::loading::finish();
    bump_refresh_generation();
    let services = app_services();
    let project = match services.project.detect_project(folder) {
        Ok(info) => info,
        Err(err) => {
            welcome_error(format!(
                "{}: {err}",
                nsh_core::t!("status.err_open_project")
            ));
            return;
        }
    };

    let mut folders = vec![project.root.clone()];
    let saved_prefs = state().with(|s| s.preferences.clone());
    let unloaded = tree_view::unloaded_roots_for(&project, &saved_prefs);
    let scanned = extend_roots(&mut folders, rest.to_vec())
        .and_then(|_| scan_folders_excluding(&folders, &unloaded, &saved_prefs));

    let (tree_nodes, mut files, collapsed_dirs) = match scanned {
        Ok(tree) => tree,
        Err(err) => {
            welcome_error(format!(
                "{}: {err}",
                nsh_core::t!("status.err_scan_project")
            ));
            return;
        }
    };

    let db_err = services.project.save_recent_project(&project).err();
    let initial_sync_marker = options
        .initial_sync
        .then(|| super::trust::normalized(&project.root));
    let toolchain = state().with(|s| s.toolchain.clone());
    release_workspace_documents(&services);
    services.plugins.set_workspace(Some(&project.root));
    services
        .plugins
        .set_project(&project.root, Some((&project).into()));
    super::inspection::reset();
    super::todo::reset();
    crate::panels::quality::reset();
    super::migration::reset();
    super::preview::reset();
    crate::plugins::workspace_changed();
    services.lsp.configure_workspace(&project.root, &toolchain);
    let session = services
        .project
        .load_workspace_session(&project.root)
        .unwrap_or_else(|e| {
            log::warn!("Failed to load workspace session: {e}");
            None
        });
    let restored = super::session::open_tabs(
        &services,
        &project.root,
        &mut files,
        session.as_ref(),
        &saved_prefs.editor_options.file_encodings,
    );
    let mut open_tabs = restored.tabs;
    let mut active_file_index = restored.active;
    let mut lsp_documents = restored.documents;
    let mut initial_log = format!(
        "[project] {}",
        nsh_core::t!(
            "activity.opened",
            root = project.root.display(),
            count = tree_nodes.len()
        )
    );

    if open_tabs.is_empty()
        && !session.as_ref().is_some_and(|s| s.tabs.is_empty())
        && let Some(idx) = pick_initial_file_index(&files)
        && let Some(entry) = files.get_mut(idx)
    {
        let encoding = super::format::encoding_rule_for(
            &saved_prefs.editor_options.file_encodings,
            &project.root,
            &entry.full_path,
        )
        .unwrap_or(open_deveco_core::FileEncoding::Utf8);
        match super::format::read_text_with_encoding(
            services.project.as_ref(),
            encoding,
            &entry.full_path,
        ) {
            Ok(text) => {
                lsp_documents.push(idx);
                entry.content = Some(text.into());
                open_tabs.push(idx);
                active_file_index = Some(idx);
            }
            Err(err) => {
                initial_log = format!(
                    "[project] {} {}: {err}",
                    nsh_core::t!("status.err_read_file"),
                    entry.path
                );
            }
        }
    }
    open_lsp_documents(&services, &files, &lsp_documents);

    let recent_projects = match services.project.list_recent_projects() {
        Ok(records) => records.into_iter().map(record_to_recent).collect(),
        Err(_) => Vec::new(),
    };

    crate::projects::other_windows(|| {
        state().update(|s| s.recent_projects = recent_projects.clone())
    });
    let signing = services.build.signing_provider().and_then(|provider| {
        match provider.settings(&project.root) {
            Ok(settings) => Some(settings),
            Err(err) => {
                initial_log.push_str(&format!("\n[sign] {err}"));
                None
            }
        }
    });
    crate::windows::signing::close();
    crate::windows::breakpoints::close();
    let defaults = || {
        let mut profiles = configurations::defaults(&project);
        if let Some(settings) = &signing {
            for profile in &mut profiles.items {
                configurations::choose_product(&project, profile, &settings.selected_product);
            }
        }
        profiles
    };
    let (profiles, profile_error) = match services.project.load_run_configurations(&project.root) {
        Ok(Some(configs)) => (configs, None),
        Ok(None) => (defaults(), None),
        Err(e) => (defaults(), Some(e)),
    };
    services
        .lsp
        .set_workspace_product(&project.root, &profiles.items[profiles.active].product_name);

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

    let root_display = project.root.display().to_string();
    let watches = services
        .project
        .load_watches(&project.root)
        .unwrap_or_else(|e| {
            log::warn!("load watches: {e}");
            Vec::new()
        });
    let bookmarks = services
        .project
        .load_bookmarks(&project.root)
        .unwrap_or_else(|e| {
            log::warn!("load bookmarks: {e}");
            Vec::new()
        });
    let (mut debug_breakpoints, breakpoints_err) =
        match services.project.load_breakpoints(&project.root) {
            Ok(loaded) => (loaded, None),
            Err(e) => {
                log::warn!("load breakpoints: {e}");
                (DebugBreakpoints::default(), Some(e))
            }
        };
    let (missing_breakpoint_files, cleaned_breakpoints) =
        super::debug::reconcile_loaded_breakpoints(&files, &mut debug_breakpoints);
    if state().with_untracked(|s| s.screen == AppScreen::Welcome || s.project.root != project.root)
    {
        super::exit_zen_mode_for_navigation();
    }

    let mut baselines = Vec::new();
    state().update(|s| {
        if !recent_projects.is_empty() {
            s.recent_projects = recent_projects;
        }
        if s.screen == AppScreen::Welcome || s.project.root != project.root {
            super::cpp::reset(s);
            s.analysis = Default::default();
            s.output = Default::default();
            s.sync_error = None;
            s.reload = None;
            s.hvigor = None;
            s.hvigor_pending = None;
            s.compound.clear();
            s.watches = watches;
            s.compact_pane = None;
            s.dock = Default::default();
            s.dock_focus_history.clear();
            s.active_left_tab = LeftToolTab::Project;
            s.active_right_tab = RightPanelTab::Previewer;
            s.active_bottom_tab = BottomTab::BuildOutput;
            // A presentation or zen session belongs to the previous project's dock.
            s.presentation_mode = None;
            s.zen_mode = None;
        }
        s.breakpoints = debug_breakpoints.breakpoints.clone();
        s.removed_line_breakpoints.clear();
        s.exceptions = debug_breakpoints.exceptions;
        s.native_exceptions = debug_breakpoints.native_exceptions;
        s.maximized_tool = None;
        super::navigation::install(s, bookmarks);
        s.formats = Default::default();
        s.config_changes.clear();
        s.sync_error = None;
        s.cmake_changes.clear();
        s.banner_dismissed.clear();
        s.simplified_editors.clear();
        s.pending_jump = None;
        s.project = project;
        s.sync_follow_up_cpp = None;
        s.tree_nodes = tree_nodes;
        s.collapsed_dirs = collapsed_dirs;
        tree_view::invalidate(s, true);
        tree_view::apply_saved_preferences(s);
        s.member_outlines.clear();
        s.native_projects = native::index(&files);
        s.files = files;
        s.open_tabs = open_tabs;
        super::format::seed_disk_encodings(s);
        baselines = session_disk_baselines(s);
        s.groups = Default::default();
        s.active_file_index = active_file_index;
        s.workspace_files_interacted = false;
        reveal_active_ancestors(s);
        s.split_mode = None;
        s.split_file_index = None;
        s.rename_target = None;
        s.rename_draft.clear();
        s.rename_error = None;
        replace_resources(s, resources);
        s.pending_jump = None;
        refresh_active_lsp_analysis(&services, s);
        s.ohpm_modules = ohpm_modules;
        s.kit.reset();
        s.folders = folders;
        s.git_branch = None;
        if s.active_left_tab == LeftToolTab::Git {
            s.active_left_tab = LeftToolTab::Project;
        }
        if s.active_bottom_tab == BottomTab::Git {
            s.active_bottom_tab = BottomTab::BuildOutput;
        }
        super::session::restore_layout(s, session.as_ref());
        s.show_new_project_modal = false;
        s.show_clone_repo_modal = false;
        s.local_history_modal = None;
        s.preview_revision = s.preview_revision.wrapping_add(1);
        s.preview_watched = watch_err.is_none();
        s.creating_entry = false;
        s.delete_target_rel = None;
        s.signing_products = signing
            .map(|settings| settings.products)
            .unwrap_or_default();
        s.profiles = profiles;
        s.profile_editor = None;
        s.profile_delete_confirm = None;
        if let Some(err) = profile_error {
            push_log(s, format!("[configurations] {err}"));
        }
        if let Some(err) = breakpoints_err {
            push_log(s, format!("[dap] {err}"));
        } else if !missing_breakpoint_files.is_empty() {
            push_log(
                s,
                format!(
                    "[dap] {}",
                    super::debug::missing_breakpoints_message(
                        &s.project.root,
                        &missing_breakpoint_files,
                    )
                ),
            );
        }
        s.screen = AppScreen::Workspace;
        s.safe_mode = options.safe_mode;
        s.initial_sync_status = super::trust::InitialSyncStatus::Idle;
        s.initial_sync_root = initial_sync_marker;
        s.welcome_notice = db_err
            .as_ref()
            .map(|e| format!("{}: {e}", nsh_core::t!("status.err_sqlite_warn")).into());
        s.status_message = StatusText::Custom(
            format!("{}{root_display}", nsh_core::t!("status.loaded_project")).into(),
        );
        push_log(s, initial_log);
        push_log(
            s,
            format!(
                "[resource] {}",
                nsh_core::t!("activity.indexed", count = s.resources.len())
            ),
        );
        if let Some(err) = watch_err {
            push_log(
                s,
                format!("[watch] {}: {err}", nsh_core::t!("activity.watch_error")),
            );
        }
        if let Some(err) = db_err {
            push_log(
                s,
                format!("[sqlite] {}: {err}", nsh_core::t!("status.err_sqlite_warn")),
            );
        } else {
            push_log(
                s,
                format!(
                    "[sqlite] {}: {root_display}",
                    nsh_core::t!("activity.saved_recent")
                ),
            );
        }
    });
    super::ai::reset();
    super::editor::replace_disk_baselines(baselines);
    tree_view::refresh_libraries();
    if cleaned_breakpoints {
        let root = current_project_root_untracked();
        super::debug::persist_breakpoints_for(&root, &debug_breakpoints);
        super::debug::notify_pruned_breakpoints(&root, &missing_breakpoint_files);
    }
    super::scratch::refresh();
    request_tree_members();
    native::prepare(false);
    native::queue_configure(None);
    super::lsp::update_plugin_inventory();
    super::sdk::refresh_sdk_installed();
    super::testing::open();
    if options.initial_sync {
        super::trust::trigger_initial_sync();
    }
}

#[derive(Clone, Default)]
pub(crate) struct ProjectLoadToken(Arc<AtomicU64>);

impl ProjectLoadToken {
    fn begin(&self) -> u64 {
        self.0.fetch_add(1, Ordering::AcqRel).wrapping_add(1)
    }

    pub(crate) fn invalidate(&self) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }

    fn is_current(&self, generation: u64) -> bool {
        self.0.load(Ordering::Acquire) == generation
    }
}

/// Shared load token for the current project window; background workers keep
/// a clone and stop as soon as a newer switch, close, or welcome page
/// invalidates their generation.
pub(crate) fn project_load_token() -> ProjectLoadToken {
    crate::projects::local::<ProjectLoadToken>().with_untracked(Clone::clone)
}

fn invalidate_project_load() {
    project_load_token().invalidate();
}

fn open_lsp_documents(services: &AppServices, files: &[FileEntry], documents: &[usize]) {
    for &idx in documents {
        let Some(entry) = files.get(idx) else {
            continue;
        };
        let Some(text) = entry.content.as_deref() else {
            continue;
        };
        if let Err(error) = services
            .lsp
            .open_document(&entry.full_path, entry.language, text)
        {
            log::warn!("LSP open {}: {error}", entry.full_path.display());
        }
    }
}

/// Explicit document opens survive one project load and replay once the
/// restored session has populated the file table and tabs.
#[derive(Clone, Default)]
struct PendingDocuments {
    generation: u64,
    active: bool,
    requests: Vec<(PathBuf, u32)>,
}

fn pending_documents() -> Signal<PendingDocuments> {
    crate::projects::local::<PendingDocuments>()
}

/// Open explicit `file:line` requests. During an asynchronous project load
/// they wait for this window's restore stage so session restoration cannot
/// replace them; resolved paths and lines are replayed in request order.
pub(crate) fn request_open_locations(files: Vec<(PathBuf, u32)>) {
    if files.is_empty() {
        return;
    }
    let pending = pending_documents();
    if pending.with_untracked(|p| p.active) {
        pending.update(|p| p.requests.extend(files));
        return;
    }
    if state().with_untracked(|s| s.screen != AppScreen::Workspace) {
        return;
    }
    for (file, line) in files {
        open_diagnostic_location(file, line, 1);
    }
}

/// Workspace generation used to discard stale background rescans when the
/// project changes or a newer full refresh supersedes an in-flight one.
#[derive(Default)]
struct RefreshGeneration(u64);

fn bump_refresh_generation() -> u64 {
    let signal = crate::projects::local::<RefreshGeneration>();
    let next = signal.with_untracked(|g| g.0.wrapping_add(1));
    signal.set(RefreshGeneration(next));
    next
}

fn current_refresh_generation() -> u64 {
    crate::projects::local::<RefreshGeneration>().with_untracked(|g| g.0)
}

enum LoadFailure {
    OpenProject(String),
    ScanProject(String),
}

enum InitialLog {
    Opened {
        root: PathBuf,
        count: usize,
        sign_error: Option<String>,
    },
    ReadError {
        path: SharedString,
        error: String,
        sign_error: Option<String>,
    },
}

struct SessionPayload {
    project_root: PathBuf,
    files: Vec<FileEntry>,
    open_tabs: Vec<usize>,
    active_file_index: Option<usize>,
    lsp_documents: Vec<usize>,
    session: Option<open_deveco_core::WorkspaceSession>,
    signing_products: Vec<open_deveco_core::ProductSigning>,
    profiles: open_deveco_core::RunConfigurations,
    profile_error: Option<CoreError>,
    watches: Vec<String>,
    initial_log: InitialLog,
}

/// Merge the session-restored files and tabs into the file table that was
/// published together with the project tree. Returns `true` when the user
/// already opened or selected a file during restore, leaving that selection
/// authoritative instead of replacing it with the saved session.
fn merge_session_files(
    s: &mut IdeState,
    restored_files: &[FileEntry],
    restored_tabs: &[usize],
    restored_active: Option<usize>,
) -> bool {
    let current: std::collections::HashMap<PathBuf, usize> = s
        .files
        .iter()
        .enumerate()
        .map(|(index, file)| (file.full_path.clone(), index))
        .collect();
    let mut restored: Vec<(usize, Option<SharedString>, bool)> = Vec::new();
    for &worker_index in restored_tabs {
        let Some(file) = restored_files.get(worker_index) else {
            continue;
        };
        let Some(&index) = current.get(&file.full_path) else {
            continue;
        };
        if restored.iter().any(|(existing, ..)| *existing == index) {
            continue;
        }
        restored.push((index, file.content.clone(), file.pinned));
    }
    let preserved =
        s.workspace_files_interacted || !s.open_tabs.is_empty() || s.active_file_index.is_some();
    for (index, content, _) in &restored {
        if let Some(entry) = s.files.get_mut(*index)
            && !entry.dirty
            && entry.content.is_none()
        {
            entry.content = content.clone();
        }
    }
    if preserved {
        for (index, _, pinned) in restored {
            if s.open_tabs.contains(&index) || s.groups.closed.contains(&s.files[index].full_path) {
                continue;
            }
            s.files[index].pinned = pinned;
            s.join_group_appended(index, GroupId::PRIMARY);
        }
        return true;
    }
    s.open_tabs.clear();
    for (index, _, pinned) in restored {
        s.files[index].pinned = pinned;
        s.open_tabs.push(index);
    }
    let restored_active = restored_active
        .and_then(|worker_index| restored_files.get(worker_index))
        .and_then(|file| current.get(&file.full_path).copied())
        .filter(|index| s.open_tabs.contains(index))
        .or_else(|| s.open_tabs.first().copied());
    s.active_file_index = restored_active;
    s.groups = Default::default();
    false
}

enum LoadStage {
    Failed(LoadFailure),
    Detected {
        project: Box<ProjectInfo>,
        folders: Vec<PathBuf>,
    },
    Scanned {
        tree_nodes: Vec<ProjectTreeNode>,
        files: Vec<FileEntry>,
        collapsed_dirs: HashSet<SharedString>,
    },
    SessionReady(Box<SessionPayload>),
    Finished {
        resources: Vec<ResourceEntry>,
        ohpm_modules: Vec<OhpmModuleDeps>,
    },
}

fn send_load_stage(
    tx: &std::sync::mpsc::Sender<LoadStage>,
    token: &ProjectLoadToken,
    generation: u64,
    stage: LoadStage,
) -> bool {
    token.is_current(generation) && tx.send(stage).is_ok()
}

/// Switches to the workspace immediately, displays the loading modal, and loads
/// project detection, tree scan, session restoration, resources, and OHPM
/// metadata progressively on a background thread without blocking the UI.
#[allow(dead_code)]
pub(crate) fn open_project_async(paths: Vec<PathBuf>) {
    open_project_async_with(paths, OpenOptions::default());
}

pub(crate) fn open_project_async_with(paths: Vec<PathBuf>, options: OpenOptions) {
    let Some((folder, rest)) = paths.split_first() else {
        return;
    };
    let folder = folder.clone();
    let rest = rest.to_vec();
    let token = project_load_token();
    let generation = token.begin();
    pending_documents().set(PendingDocuments {
        generation,
        active: true,
        requests: Vec::new(),
    });
    bump_refresh_generation();

    let services = app_services();
    let catalog = services.plugins.catalog();
    let (saved_prefs, toolchain, switching_project) = state().with_untracked(|s| {
        (
            s.preferences.clone(),
            s.toolchain.clone(),
            s.screen == AppScreen::Welcome || s.project.root != folder,
        )
    });
    // Release the previous project's UI state on the engine thread before
    // spawning the worker thread (worker threads have no reactive runtime).
    release_workspace_documents(&services);
    super::editor::clear_disk_sync();
    if switching_project {
        super::exit_zen_mode_for_navigation();
    }
    let placeholder_name = folder
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("project")
        .to_owned();
    let root_display = folder.display().to_string();
    let initial_sync_marker = options
        .initial_sync
        .then(|| super::trust::normalized(&folder));
    state().update(|s| {
        if switching_project {
            super::cpp::reset(s);
            s.analysis = Default::default();
            s.output = Default::default();
            s.sync_error = None;
            s.reload = None;
            s.hvigor = None;
            s.hvigor_pending = None;
            s.compact_pane = None;
            s.dock = Default::default();
            s.dock_focus_history.clear();
            s.active_left_tab = LeftToolTab::Project;
            s.active_right_tab = RightPanelTab::Previewer;
            s.active_bottom_tab = BottomTab::BuildOutput;
            s.presentation_mode = None;
            s.zen_mode = None;
        }
        s.project = ProjectInfo {
            arkui_x: None,
            name: placeholder_name,
            root: folder.clone(),
            bundle_name: None,
            modules: Vec::new(),
            products: Vec::new(),
            build_modes: Vec::new(),
        };
        s.folders = vec![folder.clone()];
        s.tree_nodes.clear();
        s.collapsed_dirs.clear();
        tree_view::invalidate(s, true);
        s.member_outlines.clear();
        s.files.clear();
        s.open_tabs.clear();
        s.groups = Default::default();
        s.active_file_index = None;
        s.workspace_files_interacted = false;
        s.split_ratio = None;
        s.split_mode = None;
        s.split_file_index = None;
        s.show_new_project_modal = false;
        s.show_clone_repo_modal = false;
        s.local_history_modal = None;
        s.screen = AppScreen::Workspace;
        s.safe_mode = options.safe_mode;
        s.initial_sync_status = super::trust::InitialSyncStatus::Idle;
        s.initial_sync_root = initial_sync_marker;
        s.status_message = StatusText::Custom(
            format!("{}{root_display}", nsh_core::t!("loading.opening_project")).into(),
        );
    });
    super::loading::begin_project(
        nsh_core::t!("loading.opening_project"),
        nsh_core::t!("loading.detecting_project"),
        Some(10),
    );

    let (tx, rx) = std::sync::mpsc::channel::<LoadStage>();
    let worker_services = services.clone();
    let worker_token = token.clone();
    std::thread::spawn(move || {
        if !worker_token.is_current(generation) {
            return;
        }
        let project = match worker_services.project.detect_project(&folder) {
            Ok(info) => info,
            Err(err) => {
                send_load_stage(
                    &tx,
                    &worker_token,
                    generation,
                    LoadStage::Failed(LoadFailure::OpenProject(err.to_string())),
                );
                return;
            }
        };
        if !worker_token.is_current(generation) {
            return;
        }
        let mut folders = vec![project.root.clone()];
        let unloaded = tree_view::unloaded_roots_for(&project, &saved_prefs);
        if let Err(err) = extend_roots_with(worker_services.project.as_ref(), &mut folders, rest) {
            send_load_stage(
                &tx,
                &worker_token,
                generation,
                LoadStage::Failed(LoadFailure::ScanProject(err.to_string())),
            );
            return;
        }
        if !send_load_stage(
            &tx,
            &worker_token,
            generation,
            LoadStage::Detected {
                project: Box::new(project.clone()),
                folders: folders.clone(),
            },
        ) {
            return;
        }

        let (tree_nodes, mut files, collapsed_dirs) = match scan_folders_with(
            worker_services.project.as_ref(),
            catalog.as_ref(),
            &folders,
            &unloaded,
            &saved_prefs,
        ) {
            Ok(tree) => tree,
            Err(err) => {
                send_load_stage(
                    &tx,
                    &worker_token,
                    generation,
                    LoadStage::Failed(LoadFailure::ScanProject(err.to_string())),
                );
                return;
            }
        };
        let tree_count = tree_nodes.len();
        if !send_load_stage(
            &tx,
            &worker_token,
            generation,
            LoadStage::Scanned {
                tree_nodes,
                files: files.clone(),
                collapsed_dirs,
            },
        ) {
            return;
        }
        if !worker_token.is_current(generation) {
            return;
        }

        let session = worker_services
            .project
            .load_workspace_session(&project.root)
            .unwrap_or_else(|e| {
                log::warn!("Failed to load workspace session: {e}");
                None
            });
        if !worker_token.is_current(generation) {
            return;
        }
        let restored = super::session::open_tabs(
            &worker_services,
            &project.root,
            &mut files,
            session.as_ref(),
            &saved_prefs.editor_options.file_encodings,
        );
        let mut open_tabs = restored.tabs;
        let mut active_file_index = restored.active;
        let mut lsp_documents = restored.documents;
        let mut read_error = None;
        if open_tabs.is_empty()
            && !session.as_ref().is_some_and(|s| s.tabs.is_empty())
            && let Some(idx) = pick_initial_file_index(&files)
            && let Some(entry) = files.get_mut(idx)
        {
            let encoding = super::format::encoding_rule_for(
                &saved_prefs.editor_options.file_encodings,
                &project.root,
                &entry.full_path,
            )
            .unwrap_or(open_deveco_core::FileEncoding::Utf8);
            match super::format::read_text_with_encoding(
                worker_services.project.as_ref(),
                encoding,
                &entry.full_path,
            ) {
                Ok(text) => {
                    lsp_documents.push(idx);
                    entry.content = Some(text.into());
                    open_tabs.push(idx);
                    active_file_index = Some(idx);
                }
                Err(err) => {
                    read_error = Some((entry.path.clone(), err.to_string()));
                }
            }
        }
        if !worker_token.is_current(generation) {
            return;
        }
        let mut sign_error = None;
        let signing = worker_services
            .build
            .signing_provider()
            .and_then(|provider| match provider.settings(&project.root) {
                Ok(settings) => Some(settings),
                Err(err) => {
                    sign_error = Some(err.to_string());
                    None
                }
            });
        let initial_log = match read_error {
            Some((path, error)) => InitialLog::ReadError {
                path,
                error,
                sign_error,
            },
            None => InitialLog::Opened {
                root: project.root.clone(),
                count: tree_count,
                sign_error,
            },
        };
        let defaults = || {
            let mut profiles = configurations::defaults(&project);
            if let Some(settings) = &signing {
                for profile in &mut profiles.items {
                    configurations::choose_product(&project, profile, &settings.selected_product);
                }
            }
            profiles
        };
        let (profiles, profile_error) = match worker_services
            .project
            .load_run_configurations(&project.root)
        {
            Ok(Some(configs)) => (configs, None),
            Ok(None) => (defaults(), None),
            Err(e) => (defaults(), Some(e)),
        };
        let watches = worker_services
            .project
            .load_watches(&project.root)
            .unwrap_or_else(|e| {
                log::warn!("load watches: {e}");
                Vec::new()
            });
        if !send_load_stage(
            &tx,
            &worker_token,
            generation,
            LoadStage::SessionReady(Box::new(SessionPayload {
                project_root: project.root.clone(),
                files,
                open_tabs,
                active_file_index,
                lsp_documents,
                session,
                signing_products: signing
                    .map(|settings| settings.products)
                    .unwrap_or_default(),
                profiles,
                profile_error,
                watches,
                initial_log,
            })),
        ) {
            return;
        }
        if !worker_token.is_current(generation) {
            return;
        }

        let resources = worker_services
            .project
            .index_resources(&project.root)
            .unwrap_or_default();
        if !worker_token.is_current(generation) {
            return;
        }
        let ohpm_modules = worker_services
            .project
            .list_ohpm_modules(&project.root)
            .unwrap_or_default();
        send_load_stage(
            &tx,
            &worker_token,
            generation,
            LoadStage::Finished {
                resources,
                ohpm_modules,
            },
        );
    });

    // Attach the polling loop to the long-lived app/window owner so closing
    // the originating folder picker, wizard, or welcome view never cancels it.
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let mut pending_db_err: Option<CoreError> = None;
            let mut pending_cleanup: Option<(bool, DebugBreakpoints, Vec<PathBuf>)> = None;
            loop {
                let mut batch = Vec::new();
                let mut disconnected = false;
                loop {
                    match rx.try_recv() {
                        Ok(stage) => batch.push(stage),
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
                if !token.is_current(generation) {
                    return;
                }
                let mut done = false;
                for stage in batch {
                    if !token.is_current(generation) {
                        return;
                    }
                    match stage {
                        LoadStage::Failed(failure) => {
                            pending_documents().update(|p| {
                                p.active = false;
                                p.requests.clear();
                            });
                            let msg = match failure {
                                LoadFailure::OpenProject(err) => {
                                    format!("{}: {err}", nsh_core::t!("status.err_open_project"))
                                }
                                LoadFailure::ScanProject(err) => {
                                    format!("{}: {err}", nsh_core::t!("status.err_scan_project"))
                                }
                            };
                            super::loading::finish();
                            state().update(|s| {
                                s.screen = AppScreen::Welcome;
                                s.safe_mode = false;
                                s.initial_sync_root = None;
                                s.initial_sync_status = super::trust::InitialSyncStatus::Idle;
                            });
                            welcome_error(msg);
                            return;
                        }
                        LoadStage::Detected { project, folders } => {
                            let project = *project;
                            services.plugins.set_workspace(Some(&project.root));
                            services
                                .plugins
                                .set_project(&project.root, Some((&project).into()));
                            super::inspection::reset();
                            super::todo::reset();
                            crate::panels::quality::reset();
                            super::migration::reset();
                            super::preview::reset();
                            crate::plugins::workspace_changed();
                            crate::windows::signing::close();
                            crate::windows::breakpoints::close();
                            let detected_root = super::trust::normalized(&project.root);
                            state().update(|s| {
                                if options.initial_sync {
                                    s.initial_sync_root = Some(detected_root);
                                }
                                s.project = project;
                                s.folders = folders;
                                s.sync_follow_up_cpp = None;
                            });
                            super::loading::update(
                                nsh_core::t!("loading.scanning_files"),
                                Some(30),
                            );
                        }
                        LoadStage::Scanned {
                            tree_nodes,
                            files,
                            collapsed_dirs,
                        } => {
                            state().update(|s| {
                                s.tree_nodes = tree_nodes;
                                s.collapsed_dirs = collapsed_dirs;
                                s.files = files;
                                s.native_projects = native::index(&s.files);
                                s.open_tabs.clear();
                                s.groups = Default::default();
                                s.active_file_index = None;
                                s.workspace_files_interacted = false;
                                tree_view::invalidate(s, true);
                                tree_view::apply_saved_preferences(s);
                            });
                            super::editor::clear_disk_sync();
                            super::loading::tree_ready(
                                nsh_core::t!("loading.restoring_session"),
                                Some(60),
                            );
                        }
                        LoadStage::SessionReady(payload) => {
                            if !token.is_current(generation) {
                                return;
                            }
                            let SessionPayload {
                                project_root,
                                files,
                                open_tabs,
                                active_file_index,
                                lsp_documents,
                                session,
                                signing_products,
                                profiles,
                                profile_error,
                                watches,
                                initial_log,
                            } = *payload;
                            let bookmarks = services
                                .project
                                .load_bookmarks(&project_root)
                                .unwrap_or_else(|e| {
                                    log::warn!("load bookmarks: {e}");
                                    Vec::new()
                                });
                            let (mut debug_breakpoints, breakpoints_err) =
                                match services.project.load_breakpoints(&project_root) {
                                    Ok(loaded) => (loaded, None),
                                    Err(e) => {
                                        log::warn!("load breakpoints: {e}");
                                        (DebugBreakpoints::default(), Some(e))
                                    }
                                };
                            let (missing_breakpoint_files, cleaned_breakpoints) =
                                super::debug::reconcile_loaded_breakpoints(
                                    &files,
                                    &mut debug_breakpoints,
                                );
                            pending_cleanup = Some((
                                cleaned_breakpoints,
                                debug_breakpoints.clone(),
                                missing_breakpoint_files.clone(),
                            ));
                            let current_project = state().with_untracked(|s| s.project.clone());
                            pending_db_err =
                                services.project.save_recent_project(&current_project).err();
                            services.lsp.configure_workspace(&project_root, &toolchain);
                            open_lsp_documents(&services, &files, &lsp_documents);
                            services.lsp.set_workspace_product(
                                &project_root,
                                &profiles.items[profiles.active].product_name,
                            );
                            let recent_projects: Vec<RecentProject> = match services
                                .project
                                .list_recent_projects()
                            {
                                Ok(records) => records.into_iter().map(record_to_recent).collect(),
                                Err(_) => Vec::new(),
                            };
                            if !recent_projects.is_empty() {
                                let recent_copy = recent_projects.clone();
                                crate::projects::other_windows(|| {
                                    state().update(|s| s.recent_projects = recent_copy.clone())
                                });
                            }
                            let mut baselines = Vec::new();
                            state().update(|s| {
                                if !recent_projects.is_empty() {
                                    s.recent_projects = recent_projects;
                                }
                                s.watches = watches;
                                s.breakpoints = debug_breakpoints.breakpoints;
                                s.removed_line_breakpoints.clear();
                                s.exceptions = debug_breakpoints.exceptions;
                                s.native_exceptions = debug_breakpoints.native_exceptions;
                                s.maximized_tool = None;
                                super::navigation::install(s, bookmarks);
                                s.formats = Default::default();
                                s.config_changes.clear();
                                s.sync_error = None;
                                s.cmake_changes.clear();
                                s.banner_dismissed.clear();
                                s.simplified_editors.clear();
                                s.pending_jump = None;
                                s.member_outlines.clear();
                                let preserved_selection =
                                    merge_session_files(s, &files, &open_tabs, active_file_index);
                                s.native_projects = native::index(&s.files);
                                super::format::seed_disk_encodings(s);
                                baselines = session_disk_baselines(s);
                                reveal_active_ancestors(s);
                                s.rename_target = None;
                                s.rename_draft.clear();
                                s.rename_error = None;
                                s.pending_jump = None;
                                refresh_active_lsp_analysis(&services, s);
                                s.kit.reset();
                                s.git_branch = None;
                                if s.active_left_tab == LeftToolTab::Git {
                                    s.active_left_tab = LeftToolTab::Project;
                                }
                                if s.active_bottom_tab == BottomTab::Git {
                                    s.active_bottom_tab = BottomTab::BuildOutput;
                                }
                                if preserved_selection {
                                    super::session::restore_dock_layout(s, session.as_ref());
                                } else {
                                    super::session::restore_layout(s, session.as_ref());
                                }
                                s.preview_revision = s.preview_revision.wrapping_add(1);
                                s.creating_entry = false;
                                s.delete_target_rel = None;
                                s.signing_products = signing_products;
                                s.profiles = profiles;
                                s.profile_editor = None;
                                s.profile_delete_confirm = None;
                                if let Some(err) = profile_error {
                                    push_log(s, format!("[configurations] {err}"));
                                }
                                if let Some(err) = breakpoints_err {
                                    push_log(s, format!("[dap] {err}"));
                                } else if !missing_breakpoint_files.is_empty() {
                                    push_log(
                                        s,
                                        format!(
                                            "[dap] {}",
                                            super::debug::missing_breakpoints_message(
                                                &s.project.root,
                                                &missing_breakpoint_files,
                                            )
                                        ),
                                    );
                                }
                                let formatted_log = match initial_log {
                                    InitialLog::Opened {
                                        root,
                                        count,
                                        sign_error,
                                    } => {
                                        let mut line = format!(
                                            "[project] {}",
                                            nsh_core::t!(
                                                "activity.opened",
                                                root = root.display(),
                                                count = count
                                            )
                                        );
                                        if let Some(err) = sign_error {
                                            line.push_str(&format!("\n[sign] {err}"));
                                        }
                                        line
                                    }
                                    InitialLog::ReadError {
                                        path,
                                        error,
                                        sign_error,
                                    } => {
                                        let mut line = format!(
                                            "[project] {} {path}: {error}",
                                            nsh_core::t!("status.err_read_file")
                                        );
                                        if let Some(err) = sign_error {
                                            line.push_str(&format!("\n[sign] {err}"));
                                        }
                                        line
                                    }
                                };
                                push_log(s, formatted_log);
                            });
                            super::ai::reset();
                            super::editor::replace_disk_baselines(baselines);
                            let pending = pending_documents();
                            if pending.with_untracked(|p| p.active && p.generation == generation) {
                                let opens = pending.with_untracked(|p| p.requests.clone());
                                pending.update(|p| {
                                    p.active = false;
                                    p.requests.clear();
                                });
                                for (file, line) in opens {
                                    open_diagnostic_location(file, line, 1);
                                }
                            }
                            super::loading::editor_ready(
                                nsh_core::t!("loading.indexing_project"),
                                Some(85),
                            );
                        }
                        LoadStage::Finished {
                            resources,
                            ohpm_modules,
                        } => {
                            if !token.is_current(generation) {
                                return;
                            }
                            services.lsp.update_resource_index(resources.clone());
                            let folders = state().with_untracked(|s| s.folders.clone());
                            let watch_err = services.project.watch_folders(&folders).err();
                            let db_err = pending_db_err.take();
                            let root_display =
                                current_project_root_untracked().display().to_string();
                            state().update(|s| {
                                replace_resources(s, resources);
                                s.ohpm_modules = ohpm_modules;
                                s.preview_watched = watch_err.is_none();
                                s.welcome_notice = db_err.as_ref().map(|e| {
                                    format!("{}: {e}", nsh_core::t!("status.err_sqlite_warn"))
                                        .into()
                                });
                                s.status_message = StatusText::Custom(
                                    format!(
                                        "{}{root_display}",
                                        nsh_core::t!("status.loaded_project")
                                    )
                                    .into(),
                                );
                                push_log(
                                    s,
                                    format!(
                                        "[resource] {}",
                                        nsh_core::t!("activity.indexed", count = s.resources.len())
                                    ),
                                );
                                if let Some(err) = watch_err {
                                    push_log(
                                        s,
                                        format!(
                                            "[watch] {}: {err}",
                                            nsh_core::t!("activity.watch_error")
                                        ),
                                    );
                                }
                                if let Some(err) = db_err {
                                    push_log(
                                        s,
                                        format!(
                                            "[sqlite] {}: {err}",
                                            nsh_core::t!("status.err_sqlite_warn")
                                        ),
                                    );
                                } else {
                                    push_log(
                                        s,
                                        format!(
                                            "[sqlite] {}: {root_display}",
                                            nsh_core::t!("activity.saved_recent")
                                        ),
                                    );
                                }
                            });
                            super::loading::finish();
                            if let Some((true, debug_breakpoints, missing_breakpoint_files)) =
                                pending_cleanup.take()
                            {
                                let root = current_project_root_untracked();
                                super::debug::persist_breakpoints_for(&root, &debug_breakpoints);
                                super::debug::notify_pruned_breakpoints(
                                    &root,
                                    &missing_breakpoint_files,
                                );
                            }
                            super::scratch::refresh_async();
                            super::sdk::refresh_sdk_installed_async();
                            native::prepare_async(false);
                            super::trust::trigger_initial_sync();
                            // Yield a frame so the newly populated workspace stays responsive
                            // before kicking off secondary background indexing and discovery.
                            nsh_core::element::timer(std::time::Duration::from_millis(50)).await;
                            if !token.is_current(generation) {
                                return;
                            }
                            tree_view::refresh_libraries();
                            request_tree_members();
                            native::queue_configure(None);
                            super::lsp::update_plugin_inventory();
                            super::testing::open();
                            done = true;
                        }
                    }
                }
                if done || disconnected {
                    super::loading::finish();
                    return;
                }
                nsh_core::element::timer(std::time::Duration::from_millis(40)).await;
            }
        });
    });
}

type FolderTree = (Vec<ProjectTreeNode>, Vec<FileEntry>, HashSet<SharedString>);

/// Tree IDs are namespaced independently of disk paths. Identical folder
/// names and files in sibling repositories must not alias one another.
fn scan_folders_excluding(
    roots: &[PathBuf],
    unloaded: &[PathBuf],
    prefs: &open_deveco_core::IdePreferences,
) -> CoreResult<FolderTree> {
    let services = app_services();
    let catalog = services.plugins.catalog();
    scan_folders_with(
        services.project.as_ref(),
        catalog.as_ref(),
        roots,
        unloaded,
        prefs,
    )
}

fn scan_folders_with(
    project: &dyn ProjectService,
    catalog: &open_deveco_core::plugin::Catalog,
    roots: &[PathBuf],
    unloaded: &[PathBuf],
    prefs: &open_deveco_core::IdePreferences,
) -> CoreResult<FolderTree> {
    assemble_tree_filtered(roots, unloaded, prefs, catalog, |root| {
        project.list_project_files_excluding(root, unloaded)
    })
}

#[cfg(test)]
fn assemble_tree(
    roots: &[PathBuf],
    list: impl Fn(&Path) -> CoreResult<Vec<ProjectTreeItem>>,
) -> CoreResult<FolderTree> {
    let catalog = open_deveco_core::plugin::Catalog::default();
    assemble_tree_filtered(
        roots,
        &[],
        &open_deveco_core::IdePreferences::default(),
        &catalog,
        list,
    )
}

fn assemble_tree_filtered(
    roots: &[PathBuf],
    unloaded: &[PathBuf],
    prefs: &open_deveco_core::IdePreferences,
    catalog: &open_deveco_core::plugin::Catalog,
    list: impl Fn(&Path) -> CoreResult<Vec<ProjectTreeItem>>,
) -> CoreResult<FolderTree> {
    let mut tree = Vec::new();
    let mut files = Vec::new();
    let mut collapsed = HashSet::new();
    for (slot, root) in roots.iter().enumerate() {
        let mut items = list(root)?;
        items.retain(|item| {
            let path = root.join(&item.relative_path);
            !unloaded
                .iter()
                .any(|unloaded| path.as_path() != unloaded.as_path() && path.starts_with(unloaded))
                && !roots[..slot]
                    .iter()
                    .any(|prior| root.join(&item.relative_path).starts_with(prior))
        });
        let (nodes, mut entries, hidden) = build_tree_and_files_with(root, items, prefs, catalog);
        // An empty relative path names the single project root. In a
        // multi-root workspace each root keeps its numeric namespace.
        let id = if roots.len() == 1 {
            SharedString::default()
        } else {
            slot.to_string().into()
        };
        let scoped = |path: SharedString| -> SharedString {
            if id.is_empty() {
                path
            } else {
                format!("{id}/{path}").into()
            }
        };
        let label = root
            .file_name()
            .unwrap_or(root.as_os_str())
            .to_string_lossy()
            .into_owned();
        tree.push(ProjectTreeNode {
            root_path: Some(root.display().to_string().into()),
            id: id.clone(),
            name: label.into(),
            parent_id: None,
            depth: 0,
            is_dir: true,
            file_index: None,
            language: None,
            directory_role: None,
            module_kind: None,
            module_unloaded: false,
            modified_ms: None,
            member_line: None,
            member_kind: None,
            expandable: true,
        });
        for mut node in nodes {
            let module_unloaded = node.module_kind.is_some()
                && unloaded
                    .iter()
                    .any(|unloaded| root.join(node.id.as_str()) == *unloaded);
            node.id = scoped(node.id);
            node.parent_id = Some(node.parent_id.map_or_else(|| id.clone(), scoped));
            node.depth += 1;
            node.file_index = node.file_index.map(|i| i + files.len());
            node.module_unloaded = module_unloaded;
            tree.push(node);
        }
        if slot != 0 {
            for file in &mut entries {
                file.path = file.full_path.to_string_lossy().replace('\\', "/").into();
            }
        }
        files.extend(entries);
        collapsed.extend(hidden.into_iter().map(scoped));
    }
    Ok((tree, files, collapsed))
}

pub(crate) fn tree_target(id: &str) -> Option<(PathBuf, PathBuf)> {
    let roots = workspace_folders();
    if roots.len() == 1 {
        return Some((roots[0].clone(), id.into()));
    }
    let (slot, path) = id.split_once('/').unwrap_or((id, ""));
    Some((roots.get(slot.parse::<usize>().ok()?)?.clone(), path.into()))
}

#[cfg(test)]
pub(super) fn build_tree_and_files(
    root: &Path,
    items: Vec<ProjectTreeItem>,
    prefs: &open_deveco_core::IdePreferences,
) -> (Vec<ProjectTreeNode>, Vec<FileEntry>, Vec<SharedString>) {
    build_tree_and_files_with(root, items, prefs, &app_services().plugins.catalog())
}

pub(super) fn build_tree_and_files_with(
    root: &Path,
    items: Vec<ProjectTreeItem>,
    prefs: &open_deveco_core::IdePreferences,
    catalog: &open_deveco_core::plugin::Catalog,
) -> (Vec<ProjectTreeNode>, Vec<FileEntry>, Vec<SharedString>) {
    let mut tree_nodes = Vec::with_capacity(items.len());
    let mut files = Vec::new();
    let mut collapsed_dirs = Vec::new();

    for item in items {
        let node_id: SharedString = item.relative_path.clone().into();
        if item.is_dir {
            // Only expand the path to the initial document.
            collapsed_dirs.push(node_id.clone());
            tree_nodes.push(ProjectTreeNode {
                root_path: None,
                id: node_id,
                name: item.name.into(),
                parent_id: item.parent_relative_path.map(Into::into),
                depth: item.depth,
                is_dir: true,
                file_index: None,
                language: None,
                directory_role: item.directory_role,
                module_kind: item.module_kind,
                module_unloaded: false,
                modified_ms: item.modified_ms,
                member_line: None,
                member_kind: None,
                expandable: true,
            });
        } else {
            let file_idx = files.len();
            let full_path = root.join(&item.relative_path);
            let lang = super::editor::language_for_prefs_with(&full_path, prefs, catalog);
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
                root_path: None,
                id: node_id,
                name: item.name.into(),
                parent_id: item.parent_relative_path.map(Into::into),
                depth: item.depth,
                is_dir: false,
                file_index: Some(file_idx),
                language: (lang != LanguageId::PlainText).then_some(lang),
                directory_role: item.directory_role,
                module_kind: item.module_kind,
                module_unloaded: false,
                modified_ms: item.modified_ms,
                member_line: None,
                member_kind: None,
                expandable: false,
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
        .or_else(|| {
            files
                .iter()
                .position(|f| !analysis::is_package(&f.full_path))
        })
}

#[derive(Clone, Default)]
struct Missing(std::collections::HashSet<PathBuf>);
pub(crate) fn missing_recent(path: &Path) -> bool {
    crate::projects::local::<Missing>().with(|s| s.0.contains(path))
}

/// Check all recent paths, including rows hidden by search or collapsed groups.
pub(crate) fn check_recent_paths(show: impl FnOnce(Vec<PathBuf>) + 'static) {
    let paths = state().with_untracked(|s| {
        s.recent_projects
            .iter()
            .map(|p| PathBuf::from(p.path.as_str()))
            .collect::<Vec<_>>()
    });
    let service = app_services().project;
    crate::plugins::background_task(
        move |_| {
            Ok(paths
                .into_iter()
                .filter(|path| !service.project_directory_exists(path))
                .collect::<Vec<_>>())
        },
        move |result| match result {
            Ok(paths) => {
                crate::projects::local::<Missing>().set(Missing(paths.iter().cloned().collect()));
                if current_screen() == AppScreen::Welcome && welcome_tab() == WelcomeTab::Projects {
                    show(paths);
                }
            }
            Err(message) => welcome_error(message),
        },
    );
}

pub(crate) fn clean_recent_paths(paths: Vec<PathBuf>) {
    let service = app_services().project;
    crate::plugins::background_task(
        move |_| {
            let removed = service
                .remove_missing_recent_projects(&paths)
                .map_err(|e| e.to_string())?;
            let removed: HashSet<_> = removed.into_iter().collect();
            // The directory may have returned while the confirmation was open.
            let restored: HashSet<_> = paths
                .into_iter()
                .filter(|p| !removed.contains(p) && service.project_directory_exists(p))
                .collect();
            Ok((removed, restored))
        },
        |result| match result {
            Ok((removed, restored)) => {
                let forget = || {
                    state().update(|s| {
                        s.recent_projects
                            .retain(|p| !removed.contains(Path::new(p.path.as_str())))
                    });
                    crate::projects::local::<Missing>().update(|s| {
                        s.0.retain(|path| !removed.contains(path) && !restored.contains(path))
                    });
                };
                forget();
                crate::projects::other_windows(forget);
                let prefs = crate::projects::settings();
                if removed
                    .iter()
                    .any(|path| prefs.pinned.contains(path) || prefs.groups.contains_key(path))
                {
                    crate::projects::edit_settings(|s| {
                        s.pinned.retain(|p| !removed.contains(p));
                        s.groups.retain(|p, name| {
                            if !removed.contains(p) {
                                return true;
                            }
                            s.group_names.insert(name.clone());
                            false
                        });
                    });
                }
            }
            Err(message) => welcome_error(message),
        },
    )
}

pub(crate) fn recent_terminal(path: PathBuf) {
    let service = app_services().project;
    crate::plugins::background_task(
        move |_| {
            service
                .open_project_terminal(&path)
                .map_err(|e| e.to_string())
        },
        |result| {
            if let Err(message) = result {
                welcome_error(message);
            }
        },
    );
}
pub fn open_recent_project(path: &str) {
    let root = PathBuf::from(path);
    if !app_services().project.project_directory_exists(&root) {
        crate::projects::local::<Missing>().update(|s| {
            s.0.insert(root);
        });
        welcome_error(nsh_core::t!("projects.missing"));
        return;
    }
    import_and_open_project(root);
}

pub fn clone_repo_stub() {
    open_clone_repo_modal();
}

pub fn remove_recent_project(path: &str) {
    let path = Path::new(path);
    if !forget_project(path) {
        return;
    }
    let prefs = crate::projects::settings();
    if prefs.pinned.contains(path) || prefs.groups.contains_key(path) {
        crate::projects::edit_settings(|s| {
            s.pinned.remove(path);
            if let Some(name) = s.groups.remove(path) {
                s.group_names.insert(name);
            }
        });
    }
}
pub(crate) fn forget_project(path: &Path) -> bool {
    if let Err(e) = app_services().project.remove_recent_project(path) {
        welcome_error(e.to_string());
        return false;
    }
    let remove = || {
        state().update(|s| {
            s.recent_projects
                .retain(|p| Path::new(p.path.as_str()) != path)
        })
    };
    remove();
    crate::projects::other_windows(remove);
    true
}

pub(crate) fn search_modules() -> Vec<(String, PathBuf)> {
    state().with(|s| {
        s.project
            .modules
            .iter()
            .filter(|m| !tree_view::module_unloaded(s, &m.name))
            .map(|m| (m.name.clone(), m.root.clone()))
            .collect()
    })
}

pub(crate) fn is_module_root(id: &str) -> bool {
    state().with(|s| {
        s.project.modules.iter().any(|module| {
            module
                .root
                .strip_prefix(&s.project.root)
                .is_ok_and(|rel| rel.to_string_lossy().replace('\\', "/") == id)
        })
    })
}

pub(crate) fn module_is_unloaded(name: &str) -> bool {
    state().with(|s| tree_view::module_unloaded(s, name))
}

pub fn open_tree_member(index: usize, line: u32) {
    let path = state().with(|s| s.files.get(index).map(|file| file.full_path.clone()));
    if let Some(path) = path {
        super::editor::open_diagnostic_location(path, line, 1);
    }
}
pub(crate) fn search_candidates() -> Vec<PathBuf> {
    state().with(|s| s.files.iter().map(|f| f.full_path.clone()).collect())
}
pub(crate) fn show_find_results() {
    state().update(|s| s.open_tool(BottomTab::Find));
}
pub(crate) fn search_language(path: &Path) -> SharedString {
    state().with_untracked(|s| {
        s.files
            .iter()
            .find(|f| f.full_path == path)
            .map(|f| crate::highlighter::editor_language_name(path, f.language).into())
            .unwrap_or_else(|| "plaintext".into())
    })
}
pub(crate) fn search_buffers(root: &Path) -> std::collections::BTreeMap<PathBuf, String> {
    state().with_untracked(|s| {
        s.files
            .iter()
            .filter(|f| f.dirty && f.full_path.starts_with(root))
            .filter_map(|f| Some((f.full_path.clone(), f.content.as_ref()?.to_string())))
            .collect()
    })
}
pub(crate) fn dirty_search_content(path: &Path) -> Option<SharedString> {
    state().with_untracked(|s| {
        s.files
            .iter()
            .find(|f| f.dirty && f.full_path == path)?
            .content
            .clone()
    })
}
pub(crate) fn search_content(path: &Path) -> Option<SharedString> {
    state().with_untracked(|s| {
        s.files
            .iter()
            .find(|f| f.full_path == path)?
            .content
            .clone()
    })
}
pub fn current_project_root() -> PathBuf {
    state().with(|s| s.project.root.clone())
}

pub(crate) fn current_project_root_untracked() -> PathBuf {
    state().with_untracked(|s| s.project.root.clone())
}

pub(crate) fn project_modules() -> Vec<open_deveco_core::ModuleInfo> {
    state().with(|s| s.project.modules.clone())
}

pub(crate) fn project_info() -> ProjectInfo {
    state().with(|s| s.project.clone())
}

#[cfg(test)]
pub(crate) fn seed_project_context(
    root: PathBuf,
    name: &str,
    modules: Vec<open_deveco_core::ModuleInfo>,
) {
    state().update(|s| {
        s.project.root = root;
        s.project.name = name.to_owned();
        s.project.modules = modules;
    });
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
    super::mcp::stop();
    super::session::save();
    super::cloud::reset();
    crate::windows::signing::close();
    crate::windows::breakpoints::close();
    crate::panels::search::reset_workspace();
    crate::windows::resources::reset_workspace();
    crate::editor::media::reset_workspace();
    crate::editor::compare::reset_workspace();
    if super::build_busy() {
        super::cancel_active_build();
    }
    super::debug_sessions::reset();
    super::testing::reset();
    super::transfer::reset_workspace();
    super::tree_ops::reset();
    super::run_output::reset();
    super::tools::reset_workspace();
    super::git::reset();
    crate::plugins::vcs::reset_workspace();
    super::hilog::reset_workspace();
    #[cfg(feature = "terminal")]
    terminal::reset();
    crate::windows::ohpm::reset_workspace();
    super::requests::cancel_all();
    super::source::reset();
    let mut released = false;
    state().update(|s| {
        // The failure banner belongs to the outgoing project and must not
        // survive teardown, even when the screen has already returned to Welcome.
        s.sync_error = None;
        if s.screen != AppScreen::Workspace {
            return;
        }
        released = true;
        // Replace the receivers even when reopening the same directory.
        // A result sent by the previous session must never finish a new job.
        s.inboxes = Inboxes::default();
        s.profile_editor = None;
        s.profile_delete_confirm = None;
        s.job = None;
        s.reload = None;
        s.compound.clear();
        s.ohpm_modules.clear();
        s.ohpm_selected_module = 0;
        s.ohpm_notice = None;
        s.ohpm_confirmation = None;
        s.ohpm_result_source = None;
        s.ohpm_resolved_source = None;
        s.ohpm_results.clear();
        s.ohpm_selected_result = None;
        s.ohpm_search_query.clear();
        s.ohpm_result_query.clear();
        s.ohpm_search_serial = s.ohpm_search_serial.wrapping_add(1);
        super::ohpm::reset_project_categories(s);
        s.ohpm_auto_loaded_root = None;
        s.ohpm_busy = false;
        s.hide_tool(crate::store::dock::Tool::Ohpm);
        s.ohpm_page = 1;
        s.ohpm_pages = 1;
        s.ohpm_total = 0;
        for file in s.open_tabs.iter().filter_map(|&i| s.files.get(i)) {
            if let Err(err) = services.lsp.close_document(&file.full_path) {
                log::warn!("LSP close: {err}");
            }
        }
        services
            .lsp
            .set_workspace_files(&s.project.root, Vec::new());
        s.refactoring = None;
        s.refactor_preview = None;
        s.undo_prompt = None;
        s.reference_workspace.clear();
        s.plugin_preview = None;
        s.editing_symbol = false;
        s.plugin_undo = None;
        s.workspace_symbol_query.clear();
        s.workspace_symbol_results.clear();
        s.workspace_symbol_status = lsp::WorkspaceSymbolStatus::Idle;
        s.show_workspace_symbol_modal = false;
        s.outline.clear();
        native::reset(s);
        s.diagnostics.clear();
        s.folding_ranges.clear();
        s.signature_help = None;
        s.code_actions.clear();
        s.binding_edit = None;
        s.showing_actions = false;
        s.reference_results.clear();
    });
    if released {
        super::ai::reset();
        super::editor::clear_disk_sync();
    }
}

pub fn back_to_welcome() {
    invalidate_project_load();
    super::loading::finish();
    bump_refresh_generation();
    super::exit_zen_mode_for_navigation();
    crate::windows::breakpoints::close();
    super::inspection::reset();
    super::todo::reset();
    crate::panels::quality::reset();
    super::migration::reset();
    super::preview::reset();
    let services = app_services();
    release_workspace_documents(&services);
    if let Err(error) = services.lsp.shutdown() {
        log::warn!("LSP shutdown: {error}");
    }
    services.plugins.set_workspace(None);
    crate::plugins::workspace_changed();
    state().update(|s| {
        s.screen = AppScreen::Welcome;
        s.breakpoints.clear();
        s.removed_line_breakpoints.clear();
        s.exceptions = Default::default();
        s.native_exceptions = (false, false);
        s.watches.clear();
        // Do not carry a temporary presentation, zen, focus history, or hidden-tools snapshot across projects.
        s.dock_focus_history.clear();
        s.hidden_tools_snapshot = None;
        s.presentation_mode = None;
        s.zen_mode = None;
        s.safe_mode = false;
        s.initial_sync_root = None;
        s.initial_sync_status = super::trust::InitialSyncStatus::Idle;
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
    state().with(|s| tree_view::project(s, false))
}

pub fn is_dir_collapsed(dir_id: &SharedString) -> bool {
    state().with(|s| tree_view::collapsed(s, dir_id))
}

pub fn toggle_dir(dir_id: SharedString) {
    tree_view::toggle(dir_id);
}

pub fn expand_all_dirs() {
    tree_view::fold_all(false);
}

pub fn collapse_all_dirs() {
    tree_view::fold_all(true);
}

pub(super) fn reveal_active_ancestors(s: &mut IdeState) {
    tree_view::reveal_active(s);
}

pub(super) fn reveal_ancestors(s: &mut IdeState, idx: usize) {
    tree_view::reveal(s, idx, true);
}

pub fn locate_active_file() {
    state().update(|s| {
        s.open_tool(LeftToolTab::Project);
        let Some(idx) = s.active_file_index else {
            return;
        };
        reveal_ancestors(s, idx);
        if let Some(file) = s.files.get(idx) {
            s.status_message = StatusText::Custom(
                format!("{}{}", nsh_core::t!("status.located_file"), file.path).into(),
            );
        }
    });
}

pub fn project_modules_summary() -> SharedString {
    state().with(|s| {
        if s.project.modules.is_empty() {
            return nsh_core::t!("status.no_modules_detected").into();
        }
        let sdk = s
            .project
            .products
            .iter()
            .find(|p| p.name == super::configurations::active(s).product_name)
            .and_then(|p| p.compile_sdk_version.as_deref())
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
    open_diagnostic_location(entry.file_path, entry.line, 1);
}

fn watched_paths() -> std::collections::BTreeSet<PathBuf> {
    state().with_untracked(|s| s.files.iter().map(|f| f.full_path.clone()).collect())
}

// A directory operation or overflow is reported as an empty batch. Diff
// the file inventories so that a deleted subtree is not sent as "changed".
fn watched_changes(
    before: &std::collections::BTreeSet<PathBuf>,
    after: &std::collections::BTreeSet<PathBuf>,
    paths: &[PathBuf],
) -> Vec<open_deveco_core::WatchedFileChange> {
    use open_deveco_core::{WatchedFileChange, WatchedFileKind as Kind};
    let mut changes: std::collections::BTreeMap<_, _> =
        paths.iter().map(|p| (p, Kind::Changed)).collect();
    if paths.is_empty() {
        changes.extend(after.intersection(before).map(|p| (p, Kind::Changed)));
    }
    changes.extend(before.difference(after).map(|p| (p, Kind::Deleted)));
    changes.extend(after.difference(before).map(|p| (p, Kind::Created)));
    changes
        .into_iter()
        .map(|(p, kind)| WatchedFileChange {
            path: p.clone(),
            kind,
        })
        .collect()
}

#[cfg(test)]
#[test]
fn a_watcher_rename_classifies_both_ends_even_for_a_directory_event() {
    use open_deveco_core::WatchedFileKind::*;
    let before = [PathBuf::from("A"), PathBuf::from("C")].into();
    let after = [PathBuf::from("B"), PathBuf::from("C")].into();
    for paths in [
        vec![],
        vec![PathBuf::from("C"), PathBuf::from("A"), PathBuf::from("C")],
    ] {
        let kinds = watched_changes(&before, &after, &paths)
            .into_iter()
            .map(|c| c.kind)
            .collect::<Vec<_>>();
        assert_eq!(kinds, [Deleted, Created, Changed]);
    }
}

pub(super) fn replace_resources(s: &mut IdeState, resources: Vec<ResourceEntry>) {
    if s.resources != resources {
        s.resources = resources;
        s.resource_revision = s.resource_revision.wrapping_add(1);
    }
}

pub fn poll_workspace_fs_changes() {
    let services = app_services();
    let git_changed = services.project.take_git_changed();
    if services.project.take_preview_changed() {
        bump_preview_revision();
    }
    if let Some(paths) = services.project.take_workspace_changes() {
        let before = watched_paths();
        super::todo::refresh_files(&paths);
        // Only explicitly enabled workspaces may run project tooling on save.
        // Ignore generated files and lockfiles written by sync itself.
        let sync = state().with_untracked(|s| {
            let root = &s.project.root;
            !s.safe_mode
                && s.preferences.developer_tools.auto_sync.contains(root)
                && paths.iter().any(|p| {
                    let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                        return false;
                    };
                    matches!(
                        name,
                        "build-profile.json5" | "oh-package.json5" | "hvigorfile.ts"
                    ) && p.parent().is_some_and(|dir| {
                        dir == root || s.project.modules.iter().any(|m| m.root == dir)
                    })
                })
        });
        if sync && !build_busy() {
            super::trigger_sync();
        }
        super::migration::profile_changed();
        let deferred = refresh_changed_files(
            &format!("[watch] {}", nsh_core::t!("activity.tree_change")),
            &paths,
            &before,
        );
        native::queue_configure(Some(&paths));
        if !deferred {
            let events = watched_changes(&before, &watched_paths(), &paths);
            if let Err(e) = services.lsp.did_change_watched_files(&events) {
                log::warn!("LSP workspace file changes: {e}");
            }
        }
        state().with_untracked(|s| super::lsp::schedule_active_analysis(&services, s));
        if nsh_core::prelude::try_global::<()>().is_some() {
            let mut refreshed_git = false;
            for path in &paths {
                if let Some((root, relative)) = super::git::locate(path) {
                    crate::plugins::vcs::diff_tabs::refresh_path(&root, &relative);
                    refreshed_git = true;
                }
            }
            if refreshed_git && !git_changed {
                super::git::refresh();
            }
        }
    }
    if git_changed {
        super::git::rescan();
    }
}

#[cfg(test)]
pub(crate) fn seed_dirty_project_file(relative: &str) {
    seed_plugin_editor();
    state().update(|s| {
        s.files[0].full_path = s.project.root.join(relative);
        s.files[0].dirty = true;
    });
}

#[cfg(test)]
pub(crate) fn seed_search_workspace(root: PathBuf, files: &[(&str, &str, bool)]) {
    state().update(|s| {
        s.screen = AppScreen::Workspace;
        s.project.root = root.clone();
        s.project.name = root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("search")
            .to_owned();
        s.folders = vec![root.clone()];
        s.files = files
            .iter()
            .map(|(relative, content, dirty)| FileEntry {
                full_path: root.join(relative),
                path: (*relative).to_owned().into(),
                display_name: relative
                    .rsplit('/')
                    .next()
                    .unwrap_or(relative)
                    .to_owned()
                    .into(),
                language: open_deveco_core::LanguageId::ArkTs,
                content: Some((*content).to_owned().into()),
                dirty: *dirty,
                pinned: false,
            })
            .collect();
        s.active_file_index = (!s.files.is_empty()).then_some(0);
        s.open_tabs = (!s.files.is_empty()).then_some(vec![0]).unwrap_or_default();
        s.tree_nodes.clear();
        s.collapsed_dirs.clear();
        s.pending_jump = None;
    });
}

#[cfg(test)]
pub(crate) fn seed_search_buffer(relative: &str, content: &str, dirty: bool) {
    state().update(|s| {
        if let Some(file) = s
            .files
            .iter_mut()
            .find(|file| file.path.as_str() == relative)
        {
            file.content = Some(content.to_owned().into());
            file.dirty = dirty;
        }
    });
}

#[cfg(test)]
pub(crate) fn seed_history_listing(names: &[&str]) {
    state().update(|s| {
        let template = s.files[0].clone();
        s.files = names
            .iter()
            .map(|&name| FileEntry {
                path: name.to_string().into(),
                display_name: name.to_string().into(),
                full_path: s.project.root.join(name),
                content: Some("disk".into()),
                dirty: false,
                ..template.clone()
            })
            .collect();
        s.active_file_index = s.files.iter().position(|f| f.path.as_str() == "B.ets");
        s.open_tabs = s.active_file_index.into_iter().collect();
    });
}

#[cfg(test)]
pub(crate) fn seed_outline_symbols(symbols: Vec<OutlineSymbol>) {
    state().update(|s| s.outline = symbols);
}

#[cfg(test)]
pub(crate) fn seed_search_files(entries: Vec<(String, PathBuf)>) {
    state().update(|s| {
        s.screen = AppScreen::Workspace;
        s.files = entries
            .into_iter()
            .map(|(path, full_path)| {
                let display_name = full_path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
                    .to_owned();
                FileEntry {
                    full_path,
                    path: path.into(),
                    display_name: display_name.into(),
                    language: open_deveco_core::LanguageId::ArkTs,
                    content: Some(Default::default()),
                    dirty: false,
                    pinned: false,
                }
            })
            .collect();
        s.open_tabs = (0..s.files.len().min(2)).collect();
        s.active_file_index = (!s.files.is_empty()).then_some(0);
    });
}

pub(crate) fn has_dirty_path(matches: impl Fn(&Path) -> bool) -> bool {
    state().with_untracked(|s| {
        s.files
            .iter()
            .any(|file| file.dirty && matches(&file.full_path))
    })
}

/// Bring clean editor buffers and the LSP up to date after an explicit disk edit.
/// A new unsaved edit made during the background job always wins.
pub(crate) fn files_written(paths: &[PathBuf]) {
    if !paths.is_empty() {
        super::todo::refresh_files(paths);
    }
    let services = app_services();
    let wanted = state().with_untracked(|s| {
        s.files
            .iter()
            .filter(|f| !f.dirty && f.content.is_some() && paths.contains(&f.full_path))
            .map(|f| {
                (
                    f.full_path.clone(),
                    super::format::disk_encoding_for(s, &f.full_path),
                )
            })
            .collect::<Vec<_>>()
    });
    let mut contents = Vec::new();
    for (path, encoding) in wanted {
        match super::format::read_text_with_encoding(services.project.as_ref(), encoding, &path) {
            Ok(value) => contents.push((path, value)),
            Err(err) => set_status_custom(err.to_string()),
        }
    }
    if !contents.is_empty() {
        let mut bp_syncs = Vec::new();
        let mut disk_ops = Vec::new();
        state().update(|s| {
            for (path, value) in contents {
                let mut migrated = None;
                if let Some(file) = s.files.iter_mut().find(|f| f.full_path == path && !f.dirty) {
                    if let Err(err) = services.lsp.change_document(&path, file.language, &value) {
                        log::warn!("LSP refresh after edit: {err}");
                    }
                    migrated = Some((file.content.clone(), value.clone()));
                    file.content = Some(value.clone().into());
                    disk_ops.push(super::editor::DiskSyncOp::Baseline(
                        path.clone(),
                        value.into(),
                    ));
                }
                if let Some((Some(old), next)) = migrated
                    && let Some(sync) =
                        super::debug::migrate_breakpoints_on_edit(s, &path, &old, &next, false)
                {
                    bp_syncs.push(sync);
                }
            }
            s.plugin_undo = None;
            refresh_active_lsp_analysis(&services, s);
        });
        super::editor::apply_disk_sync_ops(disk_ops);
        super::debug::apply_breakpoint_edit_syncs(bp_syncs);
    }
    refresh_workspace_tree();
}

fn structure_file(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|n| n.to_str()),
        Some("app.json5" | "build-profile.json5" | "oh-package.json5")
    ) || path.ends_with("src/main/module.json5")
        || path.ends_with("src/main/config.json")
}
pub(crate) fn dirty_structure_files() -> bool {
    state().with_untracked(|s| {
        s.files.iter().any(|f| {
            f.dirty && f.full_path.starts_with(&s.project.root) && structure_file(&f.full_path)
        })
    })
}

pub(crate) fn refresh_structure(project: ProjectInfo) {
    let services = app_services();
    if project.root != current_project_root() {
        return;
    }
    let previous = configurations::active_product();
    let old = super::migration::active_levels();
    let mut bp_syncs = Vec::new();
    let mut disk_ops = Vec::new();
    state().update(|s| {
        if s.profiles == configurations::defaults(&s.project) {
            s.profiles = configurations::defaults(&project);
        }
        s.project = project;
        for i in 0..s.files.len() {
            let (dirty, has_content, full_path, language, old_content) = {
                let f = &s.files[i];
                (
                    f.dirty,
                    f.content.is_some(),
                    f.full_path.clone(),
                    f.language,
                    f.content.clone(),
                )
            };
            if dirty
                || !has_content
                || !full_path.starts_with(&s.project.root)
                || !structure_file(&full_path)
            {
                continue;
            }
            let encoding = super::format::disk_encoding_for(s, &full_path);
            match super::format::read_text_with_encoding(
                services.project.as_ref(),
                encoding,
                &full_path,
            ) {
                Ok(content) => {
                    if let Err(err) = services.lsp.change_document(&full_path, language, &content) {
                        log::warn!("Project Structure refresh: {err}");
                    }
                    if let Some(old) = old_content
                        && let Some(sync) = super::debug::migrate_breakpoints_on_edit(
                            s, &full_path, &old, &content, false,
                        )
                    {
                        bp_syncs.push(sync);
                    }
                    let shared: SharedString = content.into();
                    s.files[i].content = Some(shared.clone());
                    disk_ops.push(super::editor::DiskSyncOp::Baseline(full_path, shared));
                }
                Err(err) => log::warn!("Project Structure reload: {err}"),
            }
        }
        refresh_active_lsp_analysis(&services, s);
    });
    super::editor::apply_disk_sync_ops(disk_ops);
    super::debug::apply_breakpoint_edit_syncs(bp_syncs);
    super::migration::structure_saved(&previous, old);
    refresh_ohpm_modules();
}

pub fn refresh_workspace_tree() {
    refresh_workspace_tree_inner(&format!(
        "[project] {}",
        nsh_core::t!("activity.tree_refresh")
    ));
}

/// A normal watcher refresh preserves editor buffers. A user-confirmed
/// branch switch also reloads clean tabs from the new checkout.
pub(crate) fn refresh_after_branch_switch() {
    refresh_after_branch_switches(&[super::git::root()]);
}

pub(crate) fn refresh_after_branch_switches(roots: &[PathBuf]) {
    refresh_workspace_tree();
    let services = app_services();
    let project = services.project.clone();
    let root = current_project_root();
    let previous = state().with(|s| {
        s.open_tabs
            .iter()
            .filter_map(|i| s.files.get(*i))
            .filter(|f| {
                !f.dirty
                    && !analysis::is_package(&f.full_path)
                    && super::git::locate(&f.full_path)
                        .is_some_and(|(root, _)| roots.contains(&root))
            })
            .map(|f| (f.full_path.clone(), f.content.clone()))
            .collect::<std::collections::HashMap<_, _>>()
    });
    let paths = state().with_untracked(|s| {
        previous
            .keys()
            .map(|path| (path.clone(), super::format::disk_encoding_for(s, path)))
            .collect::<Vec<_>>()
    });
    crate::plugins::background_task(
        move |_| {
            let mut loaded = Vec::new();
            for (path, encoding) in paths {
                match super::format::read_text_with_encoding(project.as_ref(), encoding, &path) {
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
            let mut bp_syncs = Vec::new();
            let mut disk_ops = Vec::new();
            state().update(|s| {
                for (path, text) in loaded {
                    let mut migrated = None;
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
                        migrated = Some((file.content.clone(), text.clone()));
                        file.content = Some(text.clone().into());
                        disk_ops.push(super::editor::DiskSyncOp::Baseline(
                            path.clone(),
                            text.into(),
                        ));
                    }
                    if let Some((Some(old), next)) = migrated
                        && let Some(sync) =
                            super::debug::migrate_breakpoints_on_edit(s, &path, &old, &next, false)
                    {
                        bp_syncs.push(sync);
                    }
                }
                s.plugin_undo = None;
                refresh_active_lsp_analysis(&services, s);
            });
            super::editor::apply_disk_sync_ops(disk_ops);
            super::debug::apply_breakpoint_edit_syncs(bp_syncs);
        },
    );
}

pub(super) fn refresh_workspace_tree_inner(log_msg: &str) {
    refresh_side_effects(&[]);
    let services = app_services();
    let log_owned = log_msg.to_owned();
    let root = state().with(|s| s.project.root.clone());
    let roots = workspace_folders();
    let (unloaded, prefs, disk_candidates) = state().with_untracked(|s| {
        (
            tree_view::unloaded_roots_for(&s.project, &s.preferences),
            s.preferences.clone(),
            disk_candidate_paths(s, None),
        )
    });
    bump_refresh_generation();
    match scan_full_workspace(
        &services,
        &roots,
        &unloaded,
        &prefs,
        &root,
        true,
        disk_candidates,
    ) {
        Ok(scanned) => apply_scanned_refresh(&services, log_owned, &[], root, scanned),
        Err(err) => set_status_custom(err.to_string()),
    }
}

fn refresh_side_effects(paths: &[PathBuf]) {
    super::git::rescan();
    super::tools::invalidate_coverage();
    // A report emitted after the last test result is an output of the run.
    // Refresh the filesystem view without discarding that run's coverage.
    if paths.is_empty()
        || !state().with_untracked(|s| {
            paths.iter().all(|path| {
                std::iter::once(&s.project.root)
                    .chain(s.project.modules.iter().map(|m| &m.root))
                    .any(|dir| path.strip_prefix(dir).is_ok_and(super::testing::is_report))
            })
        })
    {
        super::testing::workspace_changed();
    }
    super::inspection::changed();
}

fn resources_affected_by(paths: &[PathBuf]) -> bool {
    paths.is_empty()
        || paths.iter().any(|p| {
            p.components()
                .any(|c| c.as_os_str() == "resources" || c.as_os_str() == "oh_modules")
                || matches!(
                    p.file_name().and_then(|n| n.to_str()),
                    Some("build-profile.json5" | "module.json5" | "app.json5" | "oh-package.json5")
                )
        })
}

fn disk_candidate_paths(
    s: &IdeState,
    only: Option<&[PathBuf]>,
) -> Vec<(PathBuf, open_deveco_core::FileEncoding)> {
    s.open_tabs
        .iter()
        .filter_map(|&idx| s.files.get(idx))
        .filter(|file| {
            super::format::is_text(&file.full_path)
                && !analysis::is_package(&file.full_path)
                && super::editor::has_disk_baseline(&file.full_path)
                && only.is_none_or(|paths| paths.contains(&file.full_path))
        })
        .map(|file| {
            (
                file.full_path.clone(),
                super::format::disk_encoding_for(s, &file.full_path),
            )
        })
        .collect()
}

fn read_disk_candidates(
    services: &open_deveco_core::AppServices,
    candidates: Vec<(PathBuf, open_deveco_core::FileEncoding)>,
) -> Vec<(PathBuf, String)> {
    let mut disk_reads = Vec::new();
    for (path, encoding) in candidates {
        if let Ok(text) = super::editor::read_disk_text_with_encoding(services, encoding, &path) {
            disk_reads.push((path, text));
        }
    }
    disk_reads
}

struct ScannedWorkspace {
    tree_nodes: Vec<ProjectTreeNode>,
    new_files: Vec<FileEntry>,
    resources: Option<Vec<ResourceEntry>>,
    disk_reads: Vec<(PathBuf, String)>,
}

fn scan_full_workspace(
    services: &open_deveco_core::AppServices,
    roots: &[PathBuf],
    unloaded: &[PathBuf],
    prefs: &open_deveco_core::IdePreferences,
    root: &Path,
    resources_changed: bool,
    disk_candidates: Vec<(PathBuf, open_deveco_core::FileEncoding)>,
) -> CoreResult<ScannedWorkspace> {
    let catalog = services.plugins.catalog();
    let (tree_nodes, new_files, _) = scan_folders_with(
        services.project.as_ref(),
        catalog.as_ref(),
        roots,
        unloaded,
        prefs,
    )?;
    let resources = if resources_changed {
        Some(services.project.index_resources(root).unwrap_or_default())
    } else {
        None
    };
    let disk_reads = read_disk_candidates(services, disk_candidates);
    Ok(ScannedWorkspace {
        tree_nodes,
        new_files,
        resources,
        disk_reads,
    })
}

/// A content edit to an already indexed file changes no tree inventory, so
/// only that file's entry and open buffer need refreshing.
fn is_known_file_change(paths: &[PathBuf]) -> bool {
    !paths.is_empty()
        && paths.iter().all(|path| path.is_file())
        && state().with_untracked(|s| {
            paths
                .iter()
                .all(|path| s.files.iter().any(|file| file.full_path == *path))
        })
}

fn file_modified_ms(path: &Path) -> Option<u64> {
    std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as u64)
}

/// Returns true when the refresh runs in the background and must report
/// watched-file events once the scan commits.
fn refresh_changed_files(
    log_msg: &str,
    paths: &[PathBuf],
    watched_before: &std::collections::BTreeSet<PathBuf>,
) -> bool {
    refresh_side_effects(paths);
    let services = app_services();
    let log_owned = log_msg.to_owned();
    let resources_changed = resources_affected_by(paths);
    if is_known_file_change(paths) {
        let root = state().with(|s| s.project.root.clone());
        let disk_candidates = state().with_untracked(|s| disk_candidate_paths(s, Some(paths)));
        let resources = if resources_changed {
            Some(services.project.index_resources(&root).unwrap_or_default())
        } else {
            None
        };
        let disk_reads = read_disk_candidates(&services, disk_candidates);
        apply_incremental_refresh(&services, log_owned, paths, resources, disk_reads);
        return false;
    }
    let root = state().with(|s| s.project.root.clone());
    let roots = workspace_folders();
    let (unloaded, prefs, disk_candidates) = state().with_untracked(|s| {
        (
            tree_view::unloaded_roots_for(&s.project, &s.preferences),
            s.preferences.clone(),
            disk_candidate_paths(s, None),
        )
    });
    let generation = bump_refresh_generation();
    let paths = paths.to_vec();
    let watched_before = watched_before.to_owned();
    let worker_services = services.clone();
    let worker_roots = roots.clone();
    let worker_root = root.clone();
    crate::plugins::background_task(
        move |_| {
            scan_full_workspace(
                &worker_services,
                &worker_roots,
                &unloaded,
                &prefs,
                &worker_root,
                resources_changed,
                disk_candidates,
            )
            .map_err(|err| err.to_string())
        },
        move |result| {
            if current_refresh_generation() != generation {
                return;
            }
            let current = state().with_untracked(|s| {
                (
                    s.project.root.clone(),
                    if s.folders.is_empty() {
                        vec![s.project.root.clone()]
                    } else {
                        s.folders.clone()
                    },
                )
            });
            if current != (root.clone(), roots.clone()) {
                return;
            }
            match result {
                Ok(scanned) => apply_scanned_refresh(&services, log_owned, &paths, root, scanned),
                Err(err) => set_status_custom(err),
            }
            let events = watched_changes(&watched_before, &watched_paths(), &paths);
            if let Err(e) = services.lsp.did_change_watched_files(&events) {
                log::warn!("LSP workspace file changes: {e}");
            }
            state().with_untracked(|s| super::lsp::schedule_active_analysis(&services, s));
        },
    );
    true
}

fn apply_scanned_refresh(
    services: &open_deveco_core::AppServices,
    log_owned: String,
    paths: &[PathBuf],
    root: PathBuf,
    scanned: ScannedWorkspace,
) {
    let ScannedWorkspace {
        tree_nodes,
        mut new_files,
        resources,
        disk_reads,
    } = scanned;
    if let Some(resources) = &resources {
        services.lsp.update_resource_index(resources.clone());
    }

    let mut pruned_breakpoints = None;
    let mut disk_bp_syncs = Vec::new();
    let mut disk_ops = Vec::new();
    state().update(|s| {
        s.sync_focused_group();
        // 保留已打开文件的脏缓冲、固定状态与标签顺序
        let old_by_path: Vec<FileEntry> = s.files.clone();
        let active_slot = s
            .group_tabs(s.groups.focused)
            .iter()
            .position(|&i| Some(i) == s.active_file_index)
            .unwrap_or(0);
        let old_tabs: Vec<PathBuf> = s
            .open_tabs
            .iter()
            .filter_map(|&i| old_by_path.get(i).map(|f| f.full_path.clone()))
            .collect();
        let old_active = s
            .active_file_index
            .and_then(|i| old_by_path.get(i).map(|f| f.full_path.clone()));
        let old_split = s
            .pane_index(GroupId::SPLIT)
            .and_then(|i| old_by_path.get(i).map(|f| f.full_path.clone()));

        for nf in &mut new_files {
            if let Some(prev) = old_by_path.iter().find(|o| o.full_path == nf.full_path) {
                if prev.dirty || old_tabs.contains(&nf.full_path) {
                    nf.content = prev.content.clone();
                }
                if let Some(lang) = s.formats.get(&nf.full_path).and_then(|o| o.language) {
                    nf.language = lang
                }
                nf.dirty = prev.dirty;
                nf.pinned = prev.pinned;
            }
        }

        let mut next_tabs = Vec::new();
        for p in old_tabs {
            if let Some(pos) = new_files.iter().position(|f| f.full_path == p) {
                next_tabs.push(pos);
            } else if (analysis::is_package(&p) || tree_view::supplemental(s, &p))
                && p.is_file()
                && let Some(previous) = old_by_path.iter().find(|f| f.full_path == p)
            {
                // External and ignored build outputs are absent from the project tree.
                next_tabs.push(new_files.len());
                new_files.push(previous.clone());
            } else if let Err(err) = services.lsp.close_document(&p) {
                log::warn!("LSP removed document: {err}");
            }
        }
        let next_active = old_active
            .as_ref()
            .and_then(|p| new_files.iter().position(|f| &f.full_path == p));
        let next_split = old_split.and_then(|p| new_files.iter().position(|f| f.full_path == p));

        // A filesystem event can reorder rows while a field owns focus.
        s.rename_target = s
            .rename_target
            .and_then(|i| s.files.get(i))
            .and_then(|old| new_files.iter().position(|f| f.full_path == old.full_path));
        if !tree_nodes
            .iter()
            .any(|n| n.is_dir && n.id.as_str() == s.new_entry_parent_dir)
        {
            s.creating_entry = false;
        }
        if s.delete_target_rel
            .as_ref()
            .is_some_and(|id| !tree_nodes.iter().any(|n| n.id.as_str() == id))
        {
            s.delete_target_rel = None;
        }
        s.tree_nodes = tree_nodes;
        tree_view::invalidate(s, false);
        s.member_outlines.clear();
        s.native_projects = native::index(&new_files);
        let remap = |i: usize| -> Option<usize> {
            let p = &old_by_path.get(i)?.full_path;
            new_files.iter().position(|f| &f.full_path == p)
        };
        s.groups.primary_excluded = s
            .groups
            .primary_excluded
            .iter()
            .copied()
            .filter_map(remap)
            .collect();
        for group in s.all_groups_mut() {
            group.tabs = group.tabs.iter().copied().filter_map(remap).collect();
            group.active = group.active.and_then(remap);
            group.preview = group.preview.and_then(remap);
            group
                .last_lines
                .retain(|path, _| next_tabs.iter().any(|&i| new_files[i].full_path == *path));
        }
        s.navigation
            .retain_files(new_files.iter().map(|file| file.full_path.as_path()));
        s.files = new_files;
        s.open_tabs = next_tabs;
        restore_active_tabs(s, next_active, next_split, active_slot);
        let mut reloaded_any = false;
        for (path, disk_text) in disk_reads {
            if let Some(idx) = s.files.iter().position(|f| f.full_path == path)
                && s.open_tabs.contains(&idx)
            {
                let (reloaded, sync) =
                    super::editor::reconcile_disk_file(s, services, idx, disk_text, &mut disk_ops);
                reloaded_any |= reloaded;
                if let Some(sync) = sync {
                    disk_bp_syncs.push(sync);
                }
            }
        }
        disk_ops.push(super::editor::DiskSyncOp::Retain(
            super::editor::retained_disk_paths(s),
        ));
        pruned_breakpoints = super::debug::reconcile_live_breakpoints(s);
        if s.plugin_undo
            .as_mut()
            .is_some_and(|undo| !undo.rebind(&s.files))
        {
            s.plugin_undo = None;
        }
        if reloaded_any || (old_active.is_some() && next_active.is_none()) {
            reveal_active_ancestors(s);
            refresh_active_lsp_analysis(services, s);
        }
        if let Some(resources) = resources {
            replace_resources(s, resources);
        }
        s.preview_revision = s.preview_revision.wrapping_add(1);
        s.refactoring = None;
        s.refactor_preview = None;
        s.undo_prompt = None;
        s.plugin_preview = None;
        s.workspace_symbol_results.clear();
        s.workspace_symbol_status = lsp::WorkspaceSymbolStatus::Idle;
        s.reference_workspace.clear();
        s.reference_results.clear();
        super::banners::note_watched(s, paths);
        push_log(s, log_owned);
    });
    super::editor::apply_disk_sync_ops(disk_ops);
    crate::editor::media::invalidate_paths(paths);
    super::debug::apply_breakpoint_edit_syncs(disk_bp_syncs);
    super::navigation::flush();
    if let Some((missing_files, data)) = pruned_breakpoints {
        super::debug::persist_breakpoints_for(&root, &data);
        super::debug::clear_removed_file_breakpoints_in_session(missing_files.clone());
        super::debug::notify_pruned_breakpoints(&root, &missing_files);
    }
    tree_view::refresh_libraries();
    request_tree_members();
    native::prepare(false);
    super::lsp::update_plugin_inventory();
}

fn apply_incremental_refresh(
    services: &open_deveco_core::AppServices,
    log_owned: String,
    paths: &[PathBuf],
    resources: Option<Vec<ResourceEntry>>,
    disk_reads: Vec<(PathBuf, String)>,
) {
    if let Some(resources) = &resources {
        services.lsp.update_resource_index(resources.clone());
    }
    let mut bp_syncs = Vec::new();
    let mut disk_ops = Vec::new();
    let mut reloaded_any = false;
    state().update(|s| {
        s.sync_focused_group();
        let mut modified = std::collections::HashMap::new();
        for path in paths {
            if let Some(idx) = s.files.iter().position(|f| f.full_path == *path) {
                s.member_outlines.remove(&idx);
                modified.insert(idx, file_modified_ms(path));
            }
        }
        if !modified.is_empty() {
            for node in &mut s.tree_nodes {
                if let Some(idx) = node.file_index
                    && let Some(ms) = modified.get(&idx)
                {
                    node.modified_ms = *ms;
                }
            }
            tree_view::changed(s);
        }
        for (path, disk_text) in disk_reads {
            if let Some(idx) = s.files.iter().position(|f| f.full_path == path)
                && s.open_tabs.contains(&idx)
            {
                let (reloaded, sync) =
                    super::editor::reconcile_disk_file(s, services, idx, disk_text, &mut disk_ops);
                reloaded_any |= reloaded;
                if let Some(sync) = sync {
                    bp_syncs.push(sync);
                }
            }
        }
        if reloaded_any {
            reveal_active_ancestors(s);
            refresh_active_lsp_analysis(services, s);
        }
        if let Some(resources) = resources {
            replace_resources(s, resources);
        }
        s.preview_revision = s.preview_revision.wrapping_add(1);
        s.refactoring = None;
        s.refactor_preview = None;
        s.undo_prompt = None;
        s.plugin_preview = None;
        s.workspace_symbol_results.clear();
        s.workspace_symbol_status = lsp::WorkspaceSymbolStatus::Idle;
        s.reference_workspace.clear();
        s.reference_results.clear();
        super::banners::note_watched(s, paths);
        push_log(s, log_owned);
    });
    super::editor::apply_disk_sync_ops(disk_ops);
    crate::editor::media::invalidate_paths(paths);
    super::debug::apply_breakpoint_edit_syncs(bp_syncs);
    super::navigation::flush();
    tree_view::refresh_libraries();
    request_tree_members();
    native::prepare(false);
    super::lsp::update_plugin_inventory();
}

#[derive(Clone, Default)]
struct TreeMembersDeferred(bool);

fn set_tree_members_deferred(value: bool) {
    let slot = crate::projects::local::<TreeMembersDeferred>();
    if slot.with_untracked(|current| current.0) != value {
        slot.set(TreeMembersDeferred(value));
    }
}

/// Load member outlines for Show Members without blocking the tree projection.
pub(crate) fn request_tree_members() {
    if !tree_view::show_members() {
        return;
    }
    if super::power_save::enabled() {
        set_tree_members_deferred(true);
        return;
    }
    set_tree_members_deferred(false);
    let missing: Vec<(usize, PathBuf)> = state().with(|s| {
        let tree_files: HashSet<usize> = s
            .tree_nodes
            .iter()
            .filter_map(|node| node.file_index)
            .collect();
        s.files
            .iter()
            .enumerate()
            .filter(|(index, file)| {
                tree_files.contains(index)
                    && !s.member_outlines.contains_key(index)
                    && !analysis::is_package(&file.full_path)
            })
            .take(4000)
            .map(|(index, file)| (index, file.full_path.clone()))
            .collect()
    });
    if missing.is_empty() {
        return;
    }
    let service = app_services().project;
    let root = state().with_untracked(|s| s.project.root.clone());
    crate::plugins::background_task(
        move |_| {
            Ok(missing
                .into_iter()
                .map(|(index, path)| {
                    (
                        index,
                        service.project_file_outline(&path).unwrap_or_default(),
                    )
                })
                .collect::<Vec<_>>())
        },
        move |result| {
            if state().with_untracked(|s| s.project.root != root) {
                return;
            }
            if let Ok(rows) = result {
                state().update(|s| {
                    for (index, symbols) in rows {
                        if index < s.files.len() {
                            s.member_outlines.insert(index, symbols);
                        }
                    }
                    tree_view::changed(s);
                });
            }
        },
    );
}

/// Reload Show Members outlines after Power Save Mode exits when they were
/// deferred, using the latest file table.
pub(super) fn resume_after_power_save() {
    let pending =
        crate::projects::local::<TreeMembersDeferred>().with_untracked(|deferred| deferred.0);
    if pending {
        set_tree_members_deferred(false);
        request_tree_members();
    }
}

fn restore_active_tabs(
    s: &mut IdeState,
    active: Option<usize>,
    companion: Option<usize>,
    preferred_slot: usize,
) {
    let focused = s.groups.focused;
    s.active_file_index = active.or_else(|| {
        let group = s.group_tabs(focused);
        group.get(preferred_slot).or_else(|| group.last()).copied()
    });
    let stale_active = s
        .groups
        .group(focused)
        .is_some_and(|group| group.active != s.active_file_index);
    if stale_active {
        s.set_group_active(focused, s.active_file_index);
    }
    if s.split_mode.is_some() && s.groups.has_group(GroupId::SPLIT) {
        let next = companion.or_else(|| s.group_tabs(GroupId::SPLIT).first().copied());
        s.set_group_active(GroupId::SPLIT, next);
        if next.is_none() || s.active_file_index.is_none() {
            s.active_file_index = s.active_file_index.or(next);
            s.unsplit();
        }
    }
    if active.is_none() {
        s.pending_jump = None;
        s.signature_help = None;
        s.outline.clear();
        s.diagnostics.clear();
        s.folding_ranges.clear();
        (s.cursor_line, s.cursor_column) = (0, 0);
        (s.editor_cursor_line, s.editor_cursor_col) = (1, 1);
    }
}

pub fn begin_new_entry(parent_rel: String, is_dir: bool) {
    templates::clear();
    if tree_view::external(&parent_rel) {
        return;
    }
    super::tree_ops::cancel();
    state().update(|s| {
        s.rename_target = None;
        s.open_tool(LeftToolTab::Project);
        let parent_rel = if parent_rel.is_empty() {
            s.tree_nodes
                .first()
                .map(|n| n.id.to_string())
                .unwrap_or_default()
        } else {
            parent_rel
        };
        s.collapsed_dirs
            .remove(&SharedString::from(parent_rel.clone()));
        s.creating_entry = true;
        s.new_entry_parent_dir = parent_rel;
        s.new_entry_is_dir = is_dir;
        s.new_entry_draft.clear();
        s.new_entry_error = None;
    });
}

pub fn creating_in(parent: &str) -> bool {
    state().with(|s| s.creating_entry && s.new_entry_parent_dir == parent)
}

pub(crate) fn creation_parent() -> Option<SharedString> {
    state().with(|s| {
        s.creating_entry
            .then(|| s.new_entry_parent_dir.clone().into())
    })
}

pub(super) fn name_error(name: &str) -> Option<SharedString> {
    match name.trim() {
        "" | "." | ".." => Some(nsh_core::t!("status.err_empty_name").into()),
        value if value.contains(['/', '\\', '\0']) => {
            Some(nsh_core::t!("inline.invalid_name").into())
        }
        _ => None,
    }
}

pub fn new_entry_is_dir() -> bool {
    state().with(|s| s.new_entry_is_dir)
}

pub fn new_entry_draft() -> String {
    state().with(|s| s.new_entry_draft.clone())
}

pub fn new_entry_error() -> Option<SharedString> {
    state().with(|s| s.new_entry_error.clone())
}

pub fn set_new_entry_draft(next: String) {
    state().update(|s| {
        s.new_entry_error = name_error(&next);
        s.new_entry_draft = next;
    });
}

pub fn cancel_new_entry() {
    templates::clear();
    state().update(|s| {
        s.creating_entry = false;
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
    if !creating_in(&parent) {
        return;
    }
    if let Some(error) = name_error(&name) {
        state().update(|s| s.new_entry_error = Some(error));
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
    if !is_dir && templates::create(&root, &rel_path) {
        return;
    }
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
        s.creating_entry = false;
        s.new_entry_draft.clear();
        s.new_entry_error = None;
        let p_id: SharedString = parent.into();
        s.collapsed_dirs.remove(&p_id);
    });
    refresh_workspace_tree_inner(&format!("[fs] {}", nsh_core::t!("activity.created")));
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

pub fn deleting_entry(id: &str) -> bool {
    state().with(|s| s.delete_target_rel.as_deref() == Some(id))
}

pub fn cancel_delete_entry() {
    super::tree_ops::cancel_delete();
    state().update(|s| s.delete_target_rel = None);
}

pub fn commit_delete_entry() {
    let target = state().with(|s| s.delete_target_rel.clone());
    let Some(rel) = target else {
        return;
    };
    match super::tree_ops::delete(&rel) {
        Ok(()) => {
            state().update(|s| {
                s.delete_target_rel = None;
                s.status_message = StatusText::Custom(
                    format!("{}{rel}", nsh_core::t!("status.deleted_entry")).into(),
                );
            });
            refresh_workspace_tree_inner(&format!(
                "[fs] {}{rel}",
                nsh_core::t!("status.deleted_entry")
            ));
        }
        Err(err) => {
            state().update(|s| {
                s.delete_target_rel = None;
                s.status_message = StatusText::Custom(
                    format!("{}: {err}", nsh_core::t!("status.delete_failed")).into(),
                );
                push_log(
                    s,
                    format!(
                        "[fs] {} ({rel}): {err}",
                        nsh_core::t!("status.delete_failed")
                    ),
                );
            });
        }
    }
}

pub(crate) fn welcome_error(message: String) {
    state().update(|s| {
        s.welcome_notice = Some(message.clone().into());
        s.status_message = StatusText::Custom(message.into());
    });
}

#[cfg(test)]
pub(crate) fn seed_plugin_workspace_tree() {
    let root = PathBuf::from("/samples/Atlas");
    let (tree, mut files, collapsed) = assemble_tree(std::slice::from_ref(&root), |_| {
        Ok([
            ("entry", true),
            ("entry/src", true),
            ("entry/src/main", true),
            ("entry/src/main/ets", true),
            ("entry/src/main/ets/pages", true),
            ("entry/src/main/ets/pages/Index.ets", false),
            ("README.md", false),
        ]
        .into_iter()
        .map(|(path, is_dir)| ProjectTreeItem {
            relative_path: path.into(),
            name: path.rsplit('/').next().unwrap().into(),
            parent_relative_path: path.rsplit_once('/').map(|(parent, _)| parent.to_owned()),
            depth: path.matches('/').count(),
            is_dir,
            language: None,
            directory_role: None,
            module_kind: None,
            modified_ms: None,
        })
        .collect())
    })
    .unwrap();
    for file in &mut files {
        file.content = Some("sample".into());
    }
    state().update(|s| {
        s.screen = AppScreen::Workspace;
        s.project.name = "Atlas".into();
        s.project.root = root;
        s.files = files;
        s.tree_nodes = tree;
        s.collapsed_dirs = collapsed;
        s.active_file_index = pick_initial_file_index(&s.files);
        s.open_tabs = vec![s.active_file_index.unwrap()];
        reveal_active_ancestors(s);
    });
}

#[cfg(test)]
pub(crate) fn seed_sample_workspace_tree() {
    let root = PathBuf::from("/samples/Atlas");
    let (tree, mut files, collapsed) = assemble_tree(std::slice::from_ref(&root), |_| {
        Ok([
            ("entry", true),
            ("entry/src", true),
            ("entry/src/Index.ets", false),
            ("tools", true),
            ("tools/run.rs", false),
            ("README.md", false),
        ]
        .into_iter()
        .map(|(path, is_dir)| ProjectTreeItem {
            relative_path: path.into(),
            name: path.rsplit('/').next().unwrap().into(),
            parent_relative_path: path.rsplit_once('/').map(|(parent, _)| parent.to_owned()),
            depth: path.matches('/').count(),
            is_dir,
            language: None,
            directory_role: None,
            module_kind: None,
            modified_ms: None,
        })
        .collect())
    })
    .unwrap();
    for file in &mut files {
        file.content = Some("sample".into());
    }
    state().update(|s| {
        s.screen = AppScreen::Workspace;
        s.project.name = "Atlas".into();
        s.project.root = root;
        s.files = files;
        s.tree_nodes = tree;
        s.collapsed_dirs = collapsed;
        s.active_file_index = pick_initial_file_index(&s.files);
        s.open_tabs = vec![s.active_file_index.unwrap()];
        reveal_active_ancestors(s);
    });
}

/// Seeds a deterministic large workspace for continuous-interaction tests.
#[cfg(test)]
pub(crate) fn seed_perf_workspace(
    root: PathBuf,
    tree_files: usize,
    editor_content: &str,
    safe_mode: bool,
) {
    const EDITOR_REL: &str = "entry/src/main/ets/pages/EditorLarge.ets";
    let mut specs: Vec<(String, bool)> = vec![
        ("entry".into(), true),
        ("entry/src".into(), true),
        ("entry/src/main".into(), true),
        ("entry/src/main/ets".into(), true),
        ("entry/src/main/ets/pages".into(), true),
        (EDITOR_REL.into(), false),
    ];
    let mut dirs = HashSet::new();
    for index in 0..tree_files {
        let feature = format!("entry/src/main/ets/feature{:04}", index / 100);
        if dirs.insert(feature.clone()) {
            specs.push((feature.clone(), true));
            specs.push((format!("{feature}/pages"), true));
        }
        specs.push((format!("{feature}/pages/CartItem{index:06}.ets"), false));
    }
    specs.sort_by_key(|item| item.0.clone());
    let (tree, mut files, mut collapsed) = assemble_tree(std::slice::from_ref(&root), |_| {
        Ok(specs
            .iter()
            .map(|(path, is_dir)| ProjectTreeItem {
                relative_path: path.clone(),
                name: path.rsplit('/').next().unwrap_or(path.as_str()).into(),
                parent_relative_path: path.rsplit_once('/').map(|(parent, _)| parent.to_owned()),
                depth: path.matches('/').count(),
                is_dir: *is_dir,
                language: None,
                directory_role: None,
                module_kind: None,
                modified_ms: None,
            })
            .collect())
    })
    .unwrap();
    collapsed.retain(|id| !id.contains("/ets/feature"));
    let editor_path = root.join(EDITOR_REL);
    let shared: SharedString = editor_content.to_owned().into();
    for file in &mut files {
        file.content = Some(if file.full_path == editor_path {
            shared.clone()
        } else {
            "const value = 1;".into()
        });
    }
    let active = files
        .iter()
        .position(|file| file.full_path == editor_path)
        .unwrap_or(0);
    state().update(|s| {
        s.screen = AppScreen::Workspace;
        s.project.name = "PerfWorkspace".into();
        s.project.root = root;
        s.safe_mode = safe_mode;
        s.files = files;
        s.tree_nodes = tree;
        s.collapsed_dirs = collapsed;
        s.active_file_index = Some(active);
        s.open_tabs = vec![active];
        s.active_left_tab = LeftToolTab::Project;
        reveal_active_ancestors(s);
    });
    super::editor::record_disk_baseline(editor_path, shared);
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::platform::Os;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use std::sync::Arc;
    use std::time::Duration;

    #[component]
    fn LeaveProjectHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::theme::apply_ide_theme();
        crate::plugins::initialize();
        crate::controls::secondary_button("Leave workspace", || {
            seed_sample_workspace_tree();
            let job = execution::Job::new(Activity::Packages);
            let cancelled = job.token();
            let (tx, rx) = std::sync::mpsc::channel();
            let (package_tx, package_rx) = std::sync::mpsc::channel();
            *ohpm_search_rx_slot().lock().unwrap() = Some(rx);
            *ohpm_op_rx_slot().lock().unwrap() = Some(package_rx);
            let old_root = current_project_root();
            state().update(|s| {
                s.job = Some(job);
                s.ohpm_busy = true;
                s.ohpm_page = 7;
                s.ohpm_result_query = "old request".into();
                s.open_tool(crate::store::dock::Tool::Ohpm);
            });
            set_hilog_filter("old tag".into());
            crate::store::transfer::draft().update(|d| {
                d.context = Some(state().with_untracked(|s| s.project.clone()));
                d.busy = true;
                d.applying = true;
            });
            assert!(cancelled.owns_job());
            back_to_welcome();
            assert!(cancelled.requested());
            assert!(!cancelled.owns_job());
            assert!(!crate::store::transfer::is_open());
            assert!(!build_busy());
            state().with_untracked(|s| {
                assert_eq!(s.screen, AppScreen::Welcome);
                assert!(!s.ohpm_busy);
                assert!(s.ohpm_result_query.is_empty() && hilog_filter().is_empty());
                assert_eq!(s.ohpm_page, 1);
            });
            assert!(!crate::store::show_ohpm_window());
            assert!(
                tx.send(OhpmSearchOutcome {
                    serial: 0,
                    source: None,
                    query: String::new(),
                    root: old_root.clone(),
                    categories: Default::default(),
                    result: Err("old project".into())
                })
                .is_err()
            );
            assert!(
                package_tx
                    .send(OhpmOpOutcome {
                        root: old_root,
                        dir: PathBuf::new(),
                        manifest: PathBuf::new(),
                        project_scope: false,
                        pkg_name: String::new(),
                        op: open_deveco_core::OhpmOperation::Install,
                        before_deps: None,
                        report: Err("old project".into())
                    })
                    .is_err()
            );
            // Even a foreground job of the same kind must have its own token.
            state().update(|s| s.job = Some(execution::Job::new(Activity::Packages)));
            assert!(!cancelled.owns_job());
            state().update(|s| s.job = None);
        })
    }

    #[test]
    fn leaving_a_project_disconnects_old_jobs_and_resets_transfer_and_package_state()
    -> Result<(), String> {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            LeaveProjectHarness,
        >()))
        .unwrap();
        app.wait_for("Leave workspace")?;
        app.press("Leave workspace")
    }

    const SYNC_FAILURE_DETAIL: &str = "entry: hvigor sync failed";

    fn sync_probe_root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("open-deveco-944-{name}"))
    }

    fn seed_sync_failure(root: &Path, detail: &str) {
        crate::store::banners::seed_editor_document(
            &root.join("Index.ets").display().to_string(),
            "let value = 1;",
        );
        state().update(|s| s.sync_error = Some(detail.to_owned()));
    }

    fn seed_project_file(root: &Path) {
        crate::store::banners::seed_editor_document(
            &root.join("Index.ets").display().to_string(),
            "let value = 2;",
        );
    }

    fn sync_failure_actions() -> Vec<String> {
        crate::store::banners::for_pane(GroupId::PRIMARY)
            .banners
            .into_iter()
            .find(|banner| banner.provider == crate::editor::banner::BannerProvider::SyncFailed)
            .map(|banner| banner.actions.into_iter().map(|action| action.id).collect())
            .unwrap_or_default()
    }

    #[component]
    fn SyncFailureBoundaryHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::bind(false);
        let root_a = sync_probe_root("a");
        let root_b = sync_probe_root("b");
        let open_b = root_b.clone();
        let open_b_direct = root_b.clone();
        let open_b_file = root_b.clone();
        let probe_a = root_a.clone();
        let probe_b = root_b.clone();
        let probe = move || {
            let loading = super::loading::is_open();
            let (screen, root, error) =
                state().with(|s| (s.screen, s.project.root.clone(), s.sync_error.clone()));
            let project = if root == probe_a {
                "A"
            } else if root == probe_b {
                "B"
            } else {
                "other"
            };
            let actions = sync_failure_actions();
            format!(
                "sync-probe screen={screen:?};project={project};error={};loading={loading};actions={}",
                if error.is_some() { "yes" } else { "no" },
                if actions.is_empty() {
                    "none".to_owned()
                } else {
                    actions.join(",")
                }
            )
        };
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_2()
                    .p_1()
                    .child(
                        crate::controls::secondary_button("Load failing A", {
                            let root = root_a.clone();
                            move || {
                                open_here(vec![root.clone()]);
                                seed_sync_failure(&root, SYNC_FAILURE_DETAIL);
                            }
                        })
                        .test_id("sync.load-a"),
                    )
                    .child(
                        crate::controls::secondary_button("Open B", move || {
                            open_here(vec![open_b_direct.clone()]);
                            seed_project_file(&open_b_direct);
                        })
                        .test_id("sync.open-b"),
                    )
                    .child(
                        crate::controls::secondary_button("Open B async", move || {
                            open_project_async(vec![open_b.clone()]);
                        })
                        .test_id("sync.open-b-async"),
                    )
                    .child(
                        crate::controls::secondary_button("Open B file", move || {
                            seed_project_file(&open_b_file);
                        })
                        .test_id("sync.open-b-file"),
                    )
                    .child(
                        crate::controls::secondary_button("Back to Welcome", back_to_welcome)
                            .test_id("sync.welcome"),
                    ),
            )
            .child(view().test_id("sync.probe").child(text(probe)))
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(crate::editor::editor_pane()),
            )
    }

    fn sync_boundary_app() -> Headless {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<SyncFailureBoundaryHarness>());
        config.environment.os = Os::MacOs;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = Size::new(px(1000.), px(640.));
        Headless::start(config).unwrap()
    }

    #[test]
    fn sync_failure_retry_stays_in_owning_project_and_clears_on_project_switch()
    -> Result<(), String> {
        let mut app = sync_boundary_app();
        app.wait_for("id:sync.load-a")?;
        app.press("id:sync.load-a")?;
        app.wait_for("id:editor-banner.sync-failed")?;
        app.wait_for("id:editor-banner.sync-failed.sync-retry")?;
        app.wait_for("id:editor-banner.sync-failed.sync-logs")?;
        app.wait_for(
            "id:sync.probe >> text:/project=A;error=yes;loading=false;actions=sync-retry,sync-logs/",
        )?;

        // The owning project's retry action starts a new sync and clears the failure.
        app.press("id:editor-banner.sync-failed.sync-retry")?;
        app.wait_for_gone("id:editor-banner.sync-failed", Duration::from_secs(2))?;
        app.wait_for("id:sync.probe >> text:/project=A;error=no;/")?;

        // Re-arm the failure, then switch to project B in the same window.
        app.press("id:sync.load-a")?;
        app.wait_for("id:editor-banner.sync-failed")?;
        app.press("id:sync.open-b")?;
        app.wait_for("id:sync.probe >> text:/project=B;error=no;loading=false;actions=none/")?;
        app.wait_for_gone("id:editor-banner.sync-failed", Duration::from_secs(2))?;
        app.wait_for("id:sync.probe >> text:/project=B;error=no;loading=false;actions=none/")?;
        Ok(())
    }

    #[test]
    fn async_project_switch_and_welcome_return_clear_previous_sync_failure() -> Result<(), String> {
        let mut app = sync_boundary_app();
        app.wait_for("id:sync.load-a")?;
        app.press("id:sync.load-a")?;
        app.wait_for("id:editor-banner.sync-failed")?;
        app.press("id:sync.open-b-async")?;
        app.wait_for(
            "id:sync.probe >> text:/screen=Workspace;project=B;error=no;loading=false;actions=none/",
        )?;
        app.wait(Duration::from_millis(80))?;
        app.wait_for_gone("id:editor-banner.sync-failed", Duration::from_secs(2))?;
        app.press("id:sync.open-b-file")?;
        app.wait_for("id:sync.probe >> text:/project=B;error=no;loading=false;actions=none/")?;

        // Returning to Welcome clears the failure before B is opened again.
        app.press("id:sync.load-a")?;
        app.wait_for("id:editor-banner.sync-failed")?;
        app.press("id:sync.welcome")?;
        app.wait_for_gone("id:editor-banner.sync-failed", Duration::from_secs(2))?;
        app.wait_for(
            "id:sync.probe >> text:/screen=Welcome;project=A;error=no;loading=false;actions=none/",
        )?;
        app.press("id:sync.open-b-async")?;
        app.wait_for(
            "id:sync.probe >> text:/screen=Workspace;project=B;error=no;loading=false;actions=none/",
        )?;
        app.wait(Duration::from_millis(80))?;
        app.press("id:sync.open-b-file")?;
        app.wait_for_gone("id:editor-banner.sync-failed", Duration::from_secs(2))?;
        Ok(())
    }

    #[test]
    fn deleting_the_active_file_picks_its_neighbor_and_retires_old_analysis() {
        let mut s = IdeState {
            files: vec![
                FileEntry {
                    full_path: "f0.ets".to_string().into(),
                    path: "f0.ets".to_string().into(),
                    display_name: "f0.ets".to_string().into(),
                    language: open_deveco_core::LanguageId::PlainText,
                    content: Some(String::new().into()),
                    dirty: false,
                    pinned: false,
                },
                FileEntry {
                    full_path: "f1.ets".to_string().into(),
                    path: "f1.ets".to_string().into(),
                    display_name: "f1.ets".to_string().into(),
                    language: open_deveco_core::LanguageId::PlainText,
                    content: Some(String::new().into()),
                    dirty: false,
                    pinned: false,
                },
                FileEntry {
                    full_path: "f2.ets".to_string().into(),
                    path: "f2.ets".to_string().into(),
                    display_name: "f2.ets".to_string().into(),
                    language: open_deveco_core::LanguageId::PlainText,
                    content: Some(String::new().into()),
                    dirty: false,
                    pinned: false,
                },
                FileEntry {
                    full_path: "f3.ets".to_string().into(),
                    path: "f3.ets".to_string().into(),
                    display_name: "f3.ets".to_string().into(),
                    language: open_deveco_core::LanguageId::PlainText,
                    content: Some(String::new().into()),
                    dirty: false,
                    pinned: false,
                },
            ],
            open_tabs: vec![3, 1],
            diagnostics: vec![Diagnostic {
                file: "gone.ets".into(),
                line: 2,
                column: 1,
                severity: DiagnosticSeverity::Warning,
                code: None,
                message: "old".into(),
                range: None,
            }],
            outline: vec![OutlineSymbol {
                name: "gone".into(),
                kind: "class".into(),
                line: 1,
                depth: 0,
                ..Default::default()
            }],
            folding_ranges: vec![FoldingRange {
                start_line: 0,
                end_line: 3,
                kind: None,
            }],
            pending_jump: Some((1, 2)),
            ..Default::default()
        };
        restore_active_tabs(&mut s, None, None, 1);
        assert_eq!(s.active_file_index, Some(1));
        assert!(s.diagnostics.is_empty());
        assert!(s.outline.is_empty());
        assert!(s.folding_ranges.is_empty());
        assert!(s.pending_jump.is_none());
        s.open_tabs.clear();
        restore_active_tabs(&mut s, None, None, 0);
        assert_eq!(s.active_file_index, None);
    }

    #[component]
    fn ExternalDefinition() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        seed_plugin_editor();
        // Use a real file outside the synthetic project so the watcher
        // can distinguish a missing file from an unindexed SDK source.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        state().update(|s| s.project.root = path.with_file_name("workspace"));
        open_diagnostic_location(path.clone(), 1, 1);
        refresh_workspace_tree_inner("refresh");
        state().with_untracked(|s| {
            let i = s.active_file_index.unwrap();
            assert_eq!(s.files[i].full_path, path);
            assert!(s.open_tabs.contains(&i));
            assert!(tree_view::readonly(s, &path));
        });
        text("External definition retained")
    }

    #[test]
    fn external_definition_survives_a_project_tree_refresh_as_read_only() -> Result<(), String> {
        let config = EngineConfig::new(nsh_testing::windowed_root::<ExternalDefinition>());
        Headless::start(config)
            .unwrap()
            .wait_for("External definition retained")
    }

    #[test]
    fn unloaded_module_root_stays_visible_while_its_files_leave_the_index() {
        let root = PathBuf::from("/demo");
        let items = [
            ("entry", true),
            ("entry/src", true),
            ("entry/src/Index.ets", false),
            ("shared", true),
            ("shared/src", true),
            ("shared/src/Lib.ets", false),
        ]
        .into_iter()
        .map(|(path, is_dir)| ProjectTreeItem {
            relative_path: path.into(),
            name: path.rsplit('/').next().unwrap().into(),
            parent_relative_path: path.rsplit_once('/').map(|(parent, _)| parent.to_owned()),
            depth: path.matches('/').count(),
            is_dir,
            language: None,
            directory_role: None,
            module_kind: (!path.contains('/')).then_some(ModuleKind::Entry),
            modified_ms: None,
        })
        .collect::<Vec<_>>();
        let catalog = open_deveco_core::plugin::Catalog::default();
        let (tree, files, _) = assemble_tree_filtered(
            std::slice::from_ref(&root),
            &[root.join("entry")],
            &open_deveco_core::IdePreferences::default(),
            &catalog,
            |_| Ok(items.clone()),
        )
        .unwrap();
        assert!(
            tree.iter()
                .any(|node| node.id == "entry" && node.module_unloaded)
        );
        assert!(!tree.iter().any(|node| node.id == "entry/src"));
        assert!(tree.iter().any(|node| node.id == "shared/src/Lib.ets"));
        assert!(
            files
                .iter()
                .all(|file| file.path.as_str() == "shared/src/Lib.ets")
        );
    }

    #[test]
    fn structure_file_includes_stage_and_fa_module_descriptors() {
        assert!(structure_file(Path::new("studio/src/main/module.json5")));
        assert!(structure_file(Path::new("legacy/src/main/config.json")));
        assert!(!structure_file(Path::new("studio/resources/config.json")));
    }

    #[component]
    fn OpenProject() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::ZhCn);
        let root = PathBuf::from("/samples/Atlas");
        let (tree, mut files, collapsed) = assemble_tree(std::slice::from_ref(&root), |_| {
            Ok([
                ("entry", true),
                ("entry/src", true),
                ("entry/src/Index.ets", false),
                ("tools", true),
                ("tools/run.rs", false),
                ("README.md", false),
            ]
            .into_iter()
            .map(|(path, is_dir)| ProjectTreeItem {
                relative_path: path.into(),
                name: path.rsplit('/').next().unwrap().into(),
                parent_relative_path: path.rsplit_once('/').map(|(parent, _)| parent.to_owned()),
                depth: path.matches('/').count(),
                is_dir,
                language: None,
                directory_role: None,
                module_kind: None,
                modified_ms: None,
            })
            .collect())
        })
        .unwrap();
        for file in &mut files {
            file.content = Some("sample".into());
        }
        state().update(|s| {
            s.screen = AppScreen::Workspace;
            s.project.name = "Atlas with a long project name".into();
            s.git_branch = Some("feature/verify-toolbar-layout".into());
            s.project.root = root;
            s.files = files;
            s.tree_nodes = tree;
            s.collapsed_dirs = collapsed;
            s.active_file_index = pick_initial_file_index(&s.files);
            s.open_tabs = vec![s.active_file_index.unwrap()];
            reveal_active_ancestors(s);
            s.devices = ["workstation", "phone"]
                .map(|id| DeviceInfo {
                    id: id.to_owned(),
                    name: if id == "workstation" {
                        "A very long device model and operating system version".into()
                    } else {
                        "Test Phone".into()
                    },
                    state: DeviceState::Online,
                    is_emulator: false,
                })
                .into();
            s.selected_device_id = Some("workstation".into());
        });
        crate::workspace::workspace_shell()
    }

    #[test]
    fn project_add_menu_offers_both_entries_at_minimum_width() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<OpenProject>());
        config.viewport = Size::new(px(840.), px(560.));
        let mut app = Headless::start(config).expect("workspace");
        for action in ["新建文件", "新建文件夹"] {
            app.wait_for("新建文件或文件夹")?;
            app.press("新建文件或文件夹")?;
            app.wait_for(action)?;
            app.press(action)?;
            // The outgoing menu can still intercept a press on a narrow surface.
            app.wait_for_gone("模块…", Duration::from_secs(1))?;
            app.wait_for("id:tree-edit")?;
            app.type_text("id:tree-edit", "../file")?;
            app.wait_for("名称不能包含路径分隔符")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:tree-edit", Duration::from_secs(1))?;
            app.wait_for("id:project-node:entry/src/Index.ets")?;
        }
        Ok(())
    }

    #[test]
    fn tree_keyboard_opens_files_and_dirty_tabs_wait_for_a_close_decision() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<OpenProject>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1400.), px(928.));
        let mut ui = Headless::start(config).expect("workspace");
        let index = "id:project-node:entry/src/Index.ets";
        let timeout = Duration::from_secs(1);
        ui.wait_for(index)?;
        ui.press("id:project-node:")?;
        ui.wait_for_gone(index, timeout)?;
        ui.press_key("right")?;
        ui.wait_for(index)?;
        for key in ["down", "right", "left"] {
            ui.press_key(key)?;
        }
        ui.wait_for_gone(index, timeout)?;
        for key in ["left", "up", "home", "end", "enter"] {
            ui.press_key(key)?;
        }
        ui.wait_for("id:editor-tab-2")?;
        ui.press_key("x")?;
        ui.wait_for("id:tab-unsaved")?;
        ui.press_key("ctrl+tab")?;
        assert!(ui.screen().selected("id:editor-tab-0")?);
        ui.press_key("ctrl+shift+tab")?;
        assert!(ui.screen().selected("id:editor-tab-2")?);
        ui.press("id:close-tab-2")?;
        ui.wait_for("id:close-cancel")?;
        ui.press("id:close-cancel")?;
        ui.wait_for("xsample")?;
        ui.wait_for("id:tab-unsaved")?;
        ui.press("id:close-tab-2")?;
        ui.wait_for("id:close-discard")?;
        ui.press("id:close-discard")?;
        ui.wait_for_gone("id:editor-tab-2", timeout)?;
        ui.wait_for_gone("id:tab-unsaved", timeout)
    }

    #[test]
    fn project_tree_reuses_previews_until_double_click_or_enter() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<OpenProject>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1400.), px(928.));
        let mut ui = Headless::start(config).expect("workspace");
        let rust = "id:project-node:tools/run.rs";
        let readme = "id:project-node:README.md";
        let timeout = Duration::from_secs(1);
        ui.wait_for("全部展开")?;
        ui.press("全部展开")?;
        ui.wait_for(rust)?;
        ui.press(rust)?;
        ui.wait_for("id:editor-tab-1")?;
        ui.press_key("down")?;
        ui.wait_for("id:editor-tab-2")?;
        ui.wait_for_gone("id:editor-tab-1", timeout)?;
        assert!(ui.screen().selected(readme)?);
        ui.press_key("up")?;
        ui.wait_for("id:editor-tab-1")?;
        ui.wait_for_gone("id:editor-tab-2", timeout)?;
        ui.press_key("enter")?;
        ui.press(readme)?;
        ui.wait_for("id:editor-tab-2")?;
        ui.wait_for("id:editor-tab-1")?;
        ui.press(readme)?;
        ui.press_key("x")?;
        ui.wait_for("xsample")?;
        ui.wait_for("id:tab-unsaved")
    }

    #[test]
    fn open_workspace_tracks_selection_across_tree_tabs_and_shortcuts() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<OpenProject>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1400.), px(928.));
        let mut ui = Headless::start(config).expect("workspace");
        let index = "id:project-node:entry/src/Index.ets";
        let readme = "id:project-node:README.md";
        let root = "id:project-node:";
        let timeout = Duration::from_secs(1);
        ui.wait_for(index)?;
        ui.wait_for("全部展开")?;
        let root_row = ui.screen().layout(root)?.unwrap().bounds;
        assert!(
            (px(440.)..=px(462.)).contains(&root_row.size.width),
            "{root_row:?}"
        );
        assert!(ui.screen().selected(index)?);
        assert_eq!(
            ui.screen().layout(root)?.unwrap().bounds.size.height,
            px(20.)
        );
        assert_eq!(
            ui.screen()
                .layout("id:editor-tab-0")?
                .unwrap()
                .bounds
                .origin
                .y,
            px(40.)
        );
        ui.wait_for_gone("run.rs", timeout)?;
        ui.press("全部展开")?;
        ui.wait_for("run.rs")?;
        ui.press(readme)?;
        ui.wait_for("id:editor-tab-2")?;
        assert!(ui.screen().selected("id:editor-tab-2")?);
        ui.press_key("enter")?;
        ui.press_key("x")?;
        ui.wait_for("xsample")?;
        ui.press("全部折叠")?;
        ui.wait_for_gone(index, timeout)?;
        ui.press("id:editor-tab-0")?;
        ui.wait_for(index)?;
        assert!(ui.screen().selected(index)?);
        ui.press(root)?;
        ui.wait_for_gone(index, timeout)?;
        ui.press("定位当前文件")?;
        ui.wait_for(index)?;
        ui.press("id:close-tab-0")?;
        ui.wait_for_gone("id:editor-tab-0", timeout)?;
        assert!(ui.screen().selected(readme)?);
        ui.press_key("mod+1")?;
        ui.wait_for_gone(root, timeout)?;
        ui.press_key("mod+1")?;
        ui.wait_for(root)?;
        ui.press("id:toolbar.project")?;
        ui.wait_for("返回欢迎页")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("返回欢迎页", timeout)?;
        ui.set_viewport(Size::new(px(840.), px(560.)))?;
        ui.wait_for("id:toolbar.run")?;
        for item in [
            "toolbar.project",
            "toolbar.build",
            "toolbar.run",
            "toolbar.config-more",
        ] {
            assert!(
                !ui.screen().layout(&format!("id:{item}"))?.unwrap().clipped,
                "{item}"
            );
        }
        let device = "A very long device model and operating system version [workstation]";
        let label = ui
            .screen()
            .layout("id:toolbar.device.label")?
            .unwrap()
            .bounds;
        let run = ui.screen().layout("id:toolbar.run")?.unwrap().bounds;
        assert!(
            label.origin.x + label.size.width + px(18.) <= run.origin.x,
            "device label must leave room for its disclosure icon: {label:?} {run:?}"
        );
        ui.press(device)?;
        // The picker presents the device name and serial/version on separate lines.
        ui.wait_for("Test Phone")?;
        ui.wait_for("phone · 未知版本")?;
        ui.press("Test Phone")?;
        ui.wait_for_gone("刷新设备", timeout)?;
        ui.wait_for("Test Phone [phone]")
    }

    #[test]
    fn watcher_and_tree_refresh_reload_clean_splits_and_flag_dirty_conflicts() -> Result<(), String>
    {
        use crate::services::{app_services, set_app_services};
        use open_deveco_core::{AppServices, CoreResult, Diagnostic, LanguageId, ProjectTreeItem};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};

        struct WatcherProject {
            changes: Mutex<Option<Vec<PathBuf>>>,
            list_calls: AtomicUsize,
            resource_calls: AtomicUsize,
            resources: Mutex<Vec<ResourceEntry>>,
        }
        impl open_deveco_core::ProjectService for WatcherProject {
            fn name(&self) -> &'static str {
                "watcher-sync-test-project"
            }
            fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
                Ok(ProjectInfo {
                    arkui_x: None,
                    name: "watcher-sync".into(),
                    root: root.to_path_buf(),
                    bundle_name: None,
                    modules: Vec::new(),
                    products: Vec::new(),
                    build_modes: Vec::new(),
                })
            }
            fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
                Ok(Vec::new())
            }
            fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
                Ok(())
            }
            fn list_project_files(&self, _: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
                self.list_calls.fetch_add(1, Ordering::SeqCst);
                let item =
                    |path: &str, is_dir: bool, language: Option<LanguageId>| ProjectTreeItem {
                        relative_path: path.into(),
                        name: path.rsplit('/').next().unwrap().into(),
                        parent_relative_path: path.rsplit_once('/').map(|(p, _)| p.to_owned()),
                        depth: path.matches('/').count(),
                        is_dir,
                        language,
                        directory_role: None,
                        module_kind: None,
                        modified_ms: None,
                    };
                Ok(vec![
                    item("entry", true, None),
                    item("entry/src", true, None),
                    item("entry/src/main", true, None),
                    item("entry/src/main/resources", true, None),
                    item("entry/src/main/resources/base", true, None),
                    item("entry/src/main/resources/base/element", true, None),
                    item("A.ets", false, Some(LanguageId::ArkTs)),
                    item(
                        "entry/src/main/resources/base/element/string.json",
                        false,
                        Some(LanguageId::Json5),
                    ),
                ])
            }
            fn read_project_file(&self, path: &Path) -> CoreResult<String> {
                std::fs::read_to_string(path)
                    .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))
            }
            fn write_project_file(&self, path: &Path, content: &str) -> CoreResult<()> {
                std::fs::write(path, content)
                    .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))
            }
            fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
                Ok(())
            }
            fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
                Ok(())
            }
            fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
                Ok(())
            }
            fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
                self.resource_calls.fetch_add(1, Ordering::SeqCst);
                Ok(self.resources.lock().unwrap().clone())
            }
            fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
                Ok(Vec::new())
            }
            fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
                Ok(Default::default())
            }
            fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
                Ok(())
            }
            fn load_ui_locale(&self) -> CoreResult<Option<String>> {
                Ok(None)
            }
            fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
                Ok(())
            }
            fn load_log_level(&self) -> CoreResult<Option<String>> {
                Ok(None)
            }
            fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
                Ok(())
            }
            fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
                Ok(Default::default())
            }
            fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
                Ok(())
            }
            fn take_workspace_changed(&self) -> bool {
                false
            }
            fn take_workspace_changes(&self) -> Option<Vec<PathBuf>> {
                self.changes.lock().unwrap().take()
            }
            fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
                Ok(None)
            }
        }

        #[derive(Default)]
        struct WatcherLsp {
            changes: Mutex<Vec<(PathBuf, String)>>,
            resource_index: Mutex<Vec<ResourceEntry>>,
        }
        impl open_deveco_core::LspService for WatcherLsp {
            fn name(&self) -> &'static str {
                "watcher-sync-test-lsp"
            }
            fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
                Ok(())
            }
            fn change_document(&self, path: &Path, _: LanguageId, content: &str) -> CoreResult<()> {
                self.changes
                    .lock()
                    .unwrap()
                    .push((path.to_path_buf(), content.to_owned()));
                Ok(())
            }
            fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
                Ok(Vec::new())
            }
            fn format_document(&self, _: &Path, content: &str) -> CoreResult<String> {
                Ok(content.to_owned())
            }
            fn update_resource_index(&self, entries: Vec<ResourceEntry>) {
                *self.resource_index.lock().unwrap() = entries;
            }
        }

        struct Restore(AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
            }
        }

        use nsh_core::prelude::*;

        #[derive(Clone)]
        struct TestCtx {
            root: PathBuf,
            file: PathBuf,
            resource: PathBuf,
            project: Arc<WatcherProject>,
            lsp: Arc<WatcherLsp>,
        }
        static CTX: Mutex<Option<TestCtx>> = Mutex::new(None);
        struct ClearCtx;
        impl Drop for ClearCtx {
            fn drop(&mut self) {
                *CTX.lock().unwrap() = None;
            }
        }
        let _clear = ClearCtx;

        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        let file = root.join("A.ets");
        std::fs::write(&file, "clean_v1").unwrap();
        let resource = root.join("entry/src/main/resources/base/element/string.json");
        std::fs::create_dir_all(resource.parent().unwrap()).unwrap();
        std::fs::write(&resource, "{\"v\":1}").unwrap();

        let original = app_services();
        let _restore = Restore(original.clone());
        let project = Arc::new(WatcherProject {
            changes: Mutex::new(None),
            list_calls: AtomicUsize::new(0),
            resource_calls: AtomicUsize::new(0),
            resources: Mutex::new(Vec::new()),
        });
        let lsp = Arc::new(WatcherLsp::default());
        set_app_services(AppServices {
            project: project.clone(),
            lsp: lsp.clone(),
            ..original
        });
        *CTX.lock().unwrap() = Some(TestCtx {
            root,
            file,
            resource,
            project,
            lsp,
        });

        #[component]
        fn Harness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            let done = signal(false);
            let ctx = CTX.lock().unwrap().clone().unwrap();
            open_here(vec![ctx.root]);

            view()
                .size_full()
                .flex_col()
                .child(crate::controls::secondary_button(
                    "Run Watcher Sync Check",
                    move || {
                        let file = ctx.file.clone();
                        let resource = ctx.resource.clone();
                        let project = ctx.project.clone();
                        let lsp = ctx.lsp.clone();

                        split_tab(0, SplitDirection::Right);
                        assert_eq!(pane_content(GroupId::PRIMARY).as_str(), "clean_v1");
                        assert_eq!(pane_content(GroupId::SPLIT).as_str(), "clean_v1");
                        project.list_calls.store(0, Ordering::SeqCst);
                        project.resource_calls.store(0, Ordering::SeqCst);

                        // External write + watcher refresh updates both split panes and LSP
                        // without re-enumerating the workspace.
                        std::fs::write(&file, "clean_v2").unwrap();
                        *project.changes.lock().unwrap() = Some(vec![file.clone()]);
                        poll_workspace_fs_changes();
                        assert_eq!(pane_content(GroupId::PRIMARY).as_str(), "clean_v2");
                        assert_eq!(pane_content(GroupId::SPLIT).as_str(), "clean_v2");
                        assert!(!is_tab_dirty(0));
                        assert_eq!(project.list_calls.load(Ordering::SeqCst), 0);
                        assert_eq!(project.resource_calls.load(Ordering::SeqCst), 0);
                        assert!(
                            lsp.changes
                                .lock()
                                .unwrap()
                                .iter()
                                .any(|(p, c)| p == &file && c == "clean_v2")
                        );

                        // A dirty watcher refresh preserves the local buffer, records the
                        // disk conflict banner, and still avoids list_project_files.
                        update_active_content("dirty_local".into());
                        std::fs::write(&file, "external_while_dirty").unwrap();
                        *project.changes.lock().unwrap() = Some(vec![file.clone()]);
                        poll_workspace_fs_changes();
                        assert_eq!(
                            project.list_calls.load(Ordering::SeqCst),
                            0,
                            "dirty conflict refresh must stay incremental"
                        );
                        assert_eq!(pane_content(GroupId::PRIMARY).as_str(), "dirty_local");
                        assert_eq!(pane_content(GroupId::SPLIT).as_str(), "dirty_local");
                        assert!(is_tab_dirty(0));
                        assert_eq!(
                            pane_disk_conflict(GroupId::PRIMARY),
                            Some((file.clone(), "external_while_dirty".into()))
                        );
                        assert_eq!(
                            pane_disk_conflict(GroupId::SPLIT),
                            Some((file.clone(), "external_while_dirty".into()))
                        );

                        // Tree refresh while dirty keeps the same conflict protection.
                        refresh_workspace_tree();
                        assert_eq!(pane_content(GroupId::PRIMARY).as_str(), "dirty_local");
                        assert_eq!(pane_content(GroupId::SPLIT).as_str(), "dirty_local");
                        assert!(is_tab_dirty(0));
                        assert_eq!(
                            pane_disk_conflict(GroupId::PRIMARY),
                            Some((file, "external_while_dirty".into()))
                        );

                        // A known resource file change re-indexes resources without a
                        // full project file enumeration.
                        std::fs::write(&resource, "{\"v\":2}").unwrap();
                        *project.resources.lock().unwrap() = vec![ResourceEntry {
                            module_name: "entry".into(),
                            kind: "string".into(),
                            name: "app_name".into(),
                            resource_expr: "$r('app.string.app_name')".into(),
                            value: "Watcher".into(),
                            qualifier: "base".into(),
                            file_path: resource.clone(),
                            line: 1,
                        }];
                        project.list_calls.store(0, Ordering::SeqCst);
                        project.resource_calls.store(0, Ordering::SeqCst);
                        *project.changes.lock().unwrap() = Some(vec![resource]);
                        poll_workspace_fs_changes();
                        assert_eq!(
                            project.list_calls.load(Ordering::SeqCst),
                            0,
                            "resource change must not enumerate project files"
                        );
                        assert_eq!(project.resource_calls.load(Ordering::SeqCst), 1);
                        assert_eq!(indexed_resources().len(), 1);
                        assert_eq!(indexed_resources()[0].name, "app_name");
                        assert_eq!(lsp.resource_index.lock().unwrap().len(), 1);
                        done.set(true);
                    },
                ))
                .child(when(move || done.get(), || text("watcher-sync-ok")))
        }

        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = nsh_engine::Size::new(px(900.), px(600.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Run Watcher Sync Check")?;
        app.press("Run Watcher Sync Check")?;
        app.wait_for("watcher-sync-ok")?;
        Ok(())
    }

    #[test]
    fn watcher_full_rescans_commit_async_and_preserve_delete_rename_and_overflow()
    -> Result<(), String> {
        use crate::services::{app_services, set_app_services};
        use open_deveco_core::{AppServices, CoreResult, Diagnostic, LanguageId, ProjectTreeItem};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};

        fn scan_tree(root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
            fn walk(root: &Path, rel: &str, out: &mut Vec<ProjectTreeItem>) -> CoreResult<()> {
                let dir = if rel.is_empty() {
                    root.to_path_buf()
                } else {
                    root.join(rel)
                };
                let mut entries = std::fs::read_dir(&dir)
                    .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))?
                    .filter_map(|entry| entry.ok())
                    .collect::<Vec<_>>();
                entries.sort_by_key(|entry| entry.file_name());
                for entry in entries {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name == ".git" || name == ".DS_Store" {
                        continue;
                    }
                    let is_dir = entry
                        .file_type()
                        .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))?
                        .is_dir();
                    let relative_path = if rel.is_empty() {
                        name.clone()
                    } else {
                        format!("{rel}/{name}")
                    };
                    out.push(ProjectTreeItem {
                        relative_path: relative_path.clone(),
                        name,
                        parent_relative_path: (!rel.is_empty()).then(|| rel.to_owned()),
                        depth: relative_path.matches('/').count(),
                        is_dir,
                        language: None,
                        directory_role: None,
                        module_kind: None,
                        modified_ms: None,
                    });
                    if is_dir {
                        walk(root, &relative_path, out)?;
                    }
                }
                Ok(())
            }
            let mut items = Vec::new();
            walk(root, "", &mut items)?;
            Ok(items)
        }

        struct TreeProject {
            changes: Mutex<Option<Vec<PathBuf>>>,
            list_calls: AtomicUsize,
            list_on_ui: AtomicUsize,
            ui_thread: Mutex<Option<std::thread::ThreadId>>,
        }
        impl open_deveco_core::ProjectService for TreeProject {
            fn name(&self) -> &'static str {
                "watcher-full-test-project"
            }
            fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
                Ok(ProjectInfo {
                    arkui_x: None,
                    name: "watcher-full".into(),
                    root: root.to_path_buf(),
                    bundle_name: None,
                    modules: Vec::new(),
                    products: Vec::new(),
                    build_modes: Vec::new(),
                })
            }
            fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
                Ok(Vec::new())
            }
            fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
                Ok(())
            }
            fn list_project_files(&self, root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
                if self
                    .ui_thread
                    .lock()
                    .unwrap()
                    .as_ref()
                    .is_some_and(|ui| *ui == std::thread::current().id())
                {
                    self.list_on_ui.fetch_add(1, Ordering::SeqCst);
                }
                self.list_calls.fetch_add(1, Ordering::SeqCst);
                scan_tree(root)
            }
            fn read_project_file(&self, path: &Path) -> CoreResult<String> {
                std::fs::read_to_string(path)
                    .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))
            }
            fn write_project_file(&self, path: &Path, content: &str) -> CoreResult<()> {
                std::fs::write(path, content)
                    .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))
            }
            fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
                Ok(())
            }
            fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
                Ok(())
            }
            fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
                Ok(())
            }
            fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
                Ok(Vec::new())
            }
            fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
                Ok(Vec::new())
            }
            fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
                Ok(Default::default())
            }
            fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
                Ok(())
            }
            fn load_ui_locale(&self) -> CoreResult<Option<String>> {
                Ok(None)
            }
            fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
                Ok(())
            }
            fn load_log_level(&self) -> CoreResult<Option<String>> {
                Ok(None)
            }
            fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
                Ok(())
            }
            fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
                Ok(Default::default())
            }
            fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
                Ok(())
            }
            fn take_workspace_changed(&self) -> bool {
                false
            }
            fn take_workspace_changes(&self) -> Option<Vec<PathBuf>> {
                self.changes.lock().unwrap().take()
            }
            fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
                Ok(None)
            }
        }

        #[derive(Default)]
        struct TreeLsp {
            closed: Mutex<Vec<PathBuf>>,
            changes: Mutex<Vec<(PathBuf, String)>>,
            watched: Mutex<Vec<open_deveco_core::WatchedFileChange>>,
        }
        impl open_deveco_core::LspService for TreeLsp {
            fn name(&self) -> &'static str {
                "watcher-full-test-lsp"
            }
            fn open_document(&self, _: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
                Ok(())
            }
            fn close_document(&self, path: &Path) -> CoreResult<()> {
                self.closed.lock().unwrap().push(path.to_path_buf());
                Ok(())
            }
            fn change_document(&self, path: &Path, _: LanguageId, content: &str) -> CoreResult<()> {
                self.changes
                    .lock()
                    .unwrap()
                    .push((path.to_path_buf(), content.to_owned()));
                Ok(())
            }
            fn did_change_watched_files(
                &self,
                changes: &[open_deveco_core::WatchedFileChange],
            ) -> CoreResult<()> {
                self.watched.lock().unwrap().extend_from_slice(changes);
                Ok(())
            }
            fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
                Ok(Vec::new())
            }
            fn format_document(&self, _: &Path, content: &str) -> CoreResult<String> {
                Ok(content.to_owned())
            }
        }

        struct Restore(AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
            }
        }

        use nsh_core::prelude::*;

        #[derive(Clone)]
        struct TreeCtx {
            root: PathBuf,
            file_a: PathBuf,
            file_b: PathBuf,
            project: Arc<TreeProject>,
        }
        static TREE_CTX: Mutex<Option<TreeCtx>> = Mutex::new(None);
        struct ClearTreeCtx;
        impl Drop for ClearTreeCtx {
            fn drop(&mut self) {
                *TREE_CTX.lock().unwrap() = None;
            }
        }
        let _clear = ClearTreeCtx;

        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        let file_a = root.join("A.ets");
        let file_b = root.join("B.ets");
        let file_c = root.join("C.ets");
        let file_d = root.join("D.ets");
        std::fs::write(&file_a, "a").unwrap();
        std::fs::write(&file_b, "b").unwrap();

        let original = app_services();
        let _restore = Restore(original.clone());
        let project = Arc::new(TreeProject {
            changes: Mutex::new(None),
            list_calls: AtomicUsize::new(0),
            list_on_ui: AtomicUsize::new(0),
            ui_thread: Mutex::new(None),
        });
        let lsp = Arc::new(TreeLsp::default());
        set_app_services(AppServices {
            project: project.clone(),
            lsp: lsp.clone(),
            ..original
        });
        let project_check = project.clone();
        let lsp_check = lsp.clone();
        *TREE_CTX.lock().unwrap() = Some(TreeCtx {
            root,
            file_a: file_a.clone(),
            file_b: file_b.clone(),
            project,
        });

        #[component]
        fn Harness() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            let ctx = TREE_CTX.lock().unwrap().clone().unwrap();
            open_here(vec![ctx.root.clone()]);
            let file_a = ctx.file_a.clone();
            let project_delete = ctx.project.clone();
            let file_b = ctx.file_b.clone();
            let project_rename = ctx.project.clone();
            let file_c = ctx.root.join("C.ets");
            let file_d = ctx.root.join("D.ets");
            let project_overflow = ctx.project.clone();
            view()
                .size_full()
                .flex_col()
                .child(text(move || {
                    format!(
                        "files:{}",
                        state().with(|s| {
                            let mut names: Vec<String> =
                                s.files.iter().map(|f| f.path.to_string()).collect();
                            names.sort();
                            names.join(",")
                        })
                    )
                }))
                .child(crate::controls::secondary_button("Delete A", move || {
                    std::fs::remove_file(&file_a).unwrap();
                    *project_delete.changes.lock().unwrap() = Some(vec![file_a.clone()]);
                    *project_delete.ui_thread.lock().unwrap() = Some(std::thread::current().id());
                    poll_workspace_fs_changes();
                }))
                .child(crate::controls::secondary_button("Rename B", move || {
                    std::fs::rename(&file_b, &file_c).unwrap();
                    *project_rename.changes.lock().unwrap() =
                        Some(vec![file_b.clone(), file_c.clone()]);
                    *project_rename.ui_thread.lock().unwrap() = Some(std::thread::current().id());
                    poll_workspace_fs_changes();
                }))
                .child(crate::controls::secondary_button(
                    "Watcher Overflow",
                    move || {
                        std::fs::write(&file_d, "d").unwrap();
                        *project_overflow.changes.lock().unwrap() = Some(Vec::new());
                        *project_overflow.ui_thread.lock().unwrap() =
                            Some(std::thread::current().id());
                        poll_workspace_fs_changes();
                    },
                ))
        }

        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = nsh_engine::Size::new(px(900.), px(600.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("text:files:A.ets,B.ets")?;

        project_check.list_calls.store(0, Ordering::SeqCst);
        project_check.list_on_ui.store(0, Ordering::SeqCst);
        lsp_check.watched.lock().unwrap().clear();
        app.press("Delete A")?;
        app.wait_for("text:files:B.ets")?;
        assert!(project_check.list_calls.load(Ordering::SeqCst) >= 1);
        assert_eq!(
            project_check.list_on_ui.load(Ordering::SeqCst),
            0,
            "deleted file rescan must run off the UI thread"
        );
        assert!(
            lsp_check
                .closed
                .lock()
                .unwrap()
                .iter()
                .any(|p| p == &file_a)
        );
        assert!(
            lsp_check
                .watched
                .lock()
                .unwrap()
                .iter()
                .any(|c| c.path == file_a && c.kind == open_deveco_core::WatchedFileKind::Deleted)
        );

        project_check.list_calls.store(0, Ordering::SeqCst);
        project_check.list_on_ui.store(0, Ordering::SeqCst);
        lsp_check.watched.lock().unwrap().clear();
        app.press("Rename B")?;
        app.wait_for("text:files:C.ets")?;
        assert!(project_check.list_calls.load(Ordering::SeqCst) >= 1);
        assert_eq!(
            project_check.list_on_ui.load(Ordering::SeqCst),
            0,
            "renamed file rescan must run off the UI thread"
        );
        {
            let watched = lsp_check.watched.lock().unwrap();
            assert!(
                watched
                    .iter()
                    .any(|c| c.path == file_b
                        && c.kind == open_deveco_core::WatchedFileKind::Deleted)
            );
            assert!(
                watched
                    .iter()
                    .any(|c| c.path == file_c
                        && c.kind == open_deveco_core::WatchedFileKind::Created)
            );
        }

        project_check.list_calls.store(0, Ordering::SeqCst);
        project_check.list_on_ui.store(0, Ordering::SeqCst);
        lsp_check.watched.lock().unwrap().clear();
        app.press("Watcher Overflow")?;
        app.wait_for("text:files:C.ets,D.ets")?;
        assert!(project_check.list_calls.load(Ordering::SeqCst) >= 1);
        assert_eq!(
            project_check.list_on_ui.load(Ordering::SeqCst),
            0,
            "watcher overflow rescan must run off the UI thread"
        );
        assert!(
            lsp_check
                .watched
                .lock()
                .unwrap()
                .iter()
                .any(|c| c.path == file_d && c.kind == open_deveco_core::WatchedFileKind::Created)
        );
        Ok(())
    }

    #[test]
    fn zen_mode_exits_cleanly_on_back_to_welcome_and_project_switch() -> Result<(), String> {
        #[component]
        fn Harness() -> impl IntoElement {
            let dir_a = tempfile::tempdir().unwrap();
            let dir_b = tempfile::tempdir().unwrap();
            let root_a = open_deveco_core::path::normalize_workspace_path(dir_a.path());
            let root_b = open_deveco_core::path::normalize_workspace_path(dir_b.path());
            std::fs::write(root_a.join("build-profile.json5"), "{}").unwrap();
            std::fs::write(root_b.join("build-profile.json5"), "{}").unwrap();
            let dirs = std::rc::Rc::new((dir_a, dir_b));
            crate::project_window("proj-zen".into(), String::from("ProjZen")).content(move || {
                let _keep = dirs.clone();
                crate::projects::test_scope();
                crate::theme::apply_ide_theme();
                crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
                crate::plugins::initialize();
                super::bind_workspace_window(nsh_core::element::desktop::current_window());
                open_here(vec![root_a.clone()]);
                view()
                    .size_full()
                    .flex_col()
                    .child(text(move || {
                        format!(
                            "screen={:?}:zen={}:root={}",
                            super::current_screen(),
                            super::zen_mode_active(),
                            super::current_project_root().display()
                        )
                    }))
                    .child(crate::controls::secondary_button("Enter Zen", || {
                        super::toggle_zen_mode();
                    }))
                    .child(crate::controls::secondary_button("Switch Project", {
                        let root_b = root_b.clone();
                        move || open_here(vec![root_b.clone()])
                    }))
                    .child(crate::controls::secondary_button(
                        "Close Project",
                        back_to_welcome,
                    ))
            })
        }

        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.environment.os = nsh_core::platform::Os::Linux;
        config.environment.idiom = nsh_core::platform::Idiom::Desktop;
        config.viewport = nsh_engine::Size::new(px(1160.), px(740.));
        let mut app = nsh_testing::Headless::start(config).unwrap();
        let wait_mode = |app: &mut nsh_testing::Headless,
                         expected: nsh_core::desktop::WindowMode|
         -> Result<(), String> {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while app
                .window_state("proj-zen")?
                .is_none_or(|state| state.mode != expected)
            {
                if std::time::Instant::now() >= deadline {
                    return Err(format!("window did not reach {expected:?}"));
                }
                let _ = app.next_change(std::time::Duration::from_millis(20));
            }
            Ok(())
        };

        app.wait_for("text:/screen=Workspace:zen=false:/")?;
        wait_mode(&mut app, nsh_core::desktop::WindowMode::Normal)?;

        // Switching projects while in Zen Mode exits Zen Mode & restores Normal window.
        app.press("Enter Zen")?;
        app.wait_for("text:/screen=Workspace:zen=true:/")?;
        wait_mode(&mut app, nsh_core::desktop::WindowMode::FullScreen)?;
        app.press("Switch Project")?;
        app.wait_for("text:/screen=Workspace:zen=false:/")?;
        wait_mode(&mut app, nsh_core::desktop::WindowMode::Normal)?;

        // Closing to Welcome while in Zen Mode exits Zen Mode & restores Normal window.
        app.press("Enter Zen")?;
        app.wait_for("text:/screen=Workspace:zen=true:/")?;
        wait_mode(&mut app, nsh_core::desktop::WindowMode::FullScreen)?;
        app.press("Close Project")?;
        app.wait_for("text:/screen=Welcome:zen=false:/")?;
        wait_mode(&mut app, nsh_core::desktop::WindowMode::Normal)?;
        Ok(())
    }

    #[derive(Default)]
    struct RestoreGate {
        released: std::sync::Mutex<bool>,
        cv: std::sync::Condvar,
        entered: std::sync::atomic::AtomicBool,
    }

    impl RestoreGate {
        fn block(&self) {
            self.entered
                .store(true, std::sync::atomic::Ordering::SeqCst);
            let mut released = self.released.lock().unwrap_or_else(|e| e.into_inner());
            while !*released {
                released = self.cv.wait(released).unwrap_or_else(|e| e.into_inner());
            }
        }

        fn release(&self) {
            *self.released.lock().unwrap_or_else(|e| e.into_inner()) = true;
            self.cv.notify_all();
        }

        fn wait_entered(&self) -> Result<(), String> {
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !self.entered.load(std::sync::atomic::Ordering::SeqCst) {
                if std::time::Instant::now() >= deadline {
                    return Err("slow session restore never started".into());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(())
        }
    }

    struct ReleaseGateOnDrop(Arc<RestoreGate>);
    impl Drop for ReleaseGateOnDrop {
        fn drop(&mut self) {
            self.0.release();
        }
    }

    struct RestoreServices(AppServices);
    impl Drop for RestoreServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    fn slow_project_items(entries: &[(&str, bool)]) -> Vec<ProjectTreeItem> {
        entries
            .iter()
            .map(|(path, is_dir)| ProjectTreeItem {
                relative_path: (*path).into(),
                name: path.rsplit('/').next().unwrap().into(),
                parent_relative_path: path.rsplit_once('/').map(|(parent, _)| parent.to_owned()),
                depth: path.matches('/').count(),
                is_dir: *is_dir,
                language: None,
                directory_role: None,
                module_kind: None,
                modified_ms: None,
            })
            .collect()
    }

    struct SlowProject {
        items: std::collections::HashMap<PathBuf, Vec<ProjectTreeItem>>,
        sessions: std::collections::HashMap<PathBuf, Option<open_deveco_core::WorkspaceSession>>,
        gates: std::collections::HashMap<PathBuf, Arc<RestoreGate>>,
    }

    impl open_deveco_core::ProjectService for SlowProject {
        fn name(&self) -> &'static str {
            "slow-restore-test-project"
        }
        fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                arkui_x: None,
                name: "slow-restore".into(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
            Ok(())
        }
        fn list_project_files(&self, root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
            Ok(self.items.get(root).cloned().unwrap_or_default())
        }
        fn read_project_file(&self, path: &Path) -> CoreResult<String> {
            std::fs::read_to_string(path)
                .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))
        }
        fn write_project_file(&self, path: &Path, content: &str) -> CoreResult<()> {
            std::fs::write(path, content)
                .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))
        }
        fn rename_project_file(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(&self, _: &Path, _: &Path, _: bool) -> CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &Path, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(Default::default())
        }
        fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(&self, _: LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(Default::default())
        }
        fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn take_workspace_changes(&self) -> Option<Vec<PathBuf>> {
            None
        }
        fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
        fn load_workspace_session(
            &self,
            root: &Path,
        ) -> CoreResult<Option<open_deveco_core::WorkspaceSession>> {
            if let Some(gate) = self.gates.get(root) {
                gate.block();
            }
            Ok(self.sessions.get(root).cloned().flatten())
        }
        fn save_workspace_session(
            &self,
            _: &Path,
            _: &open_deveco_core::WorkspaceSession,
        ) -> CoreResult<()> {
            Ok(())
        }
    }

    fn saved_session(path: &str) -> Option<open_deveco_core::WorkspaceSession> {
        Some(open_deveco_core::WorkspaceSession {
            tabs: vec![open_deveco_core::WorkspaceTab {
                path: path.into(),
                pinned: false,
            }],
            active: Some(path.into()),
            left: open_deveco_core::WorkspacePanel {
                tab: "tabs.project".into(),
                visible: true,
                size: Some(270.),
            },
            ..Default::default()
        })
    }

    #[test]
    fn merge_session_files_maps_by_path_and_preserves_user_edits() {
        fn file(name: &str, content: Option<&str>, pinned: bool) -> FileEntry {
            FileEntry {
                full_path: PathBuf::from("/tmp/merge-test").join(name),
                path: name.to_string().into(),
                display_name: name.to_string().into(),
                language: open_deveco_core::LanguageId::ArkTs,
                content: content.map(|text| SharedString::from(text.to_owned())),
                dirty: false,
                pinned,
            }
        }
        let mut state = IdeState {
            files: vec![
                file("Extra.ets", None, false),
                file("A.ets", None, false),
                file("B.ets", Some("typed"), false),
            ],
            open_tabs: vec![2],
            active_file_index: Some(2),
            workspace_files_interacted: true,
            ..Default::default()
        };
        state.files[2].dirty = true;
        let restored_files = vec![
            file("A.ets", Some("alpha"), true),
            file("B.ets", Some("restored-beta"), false),
        ];
        let preserved = merge_session_files(&mut state, &restored_files, &[0, 1], Some(0));
        assert!(preserved);
        assert_eq!(state.active_file_index, Some(2));
        assert_eq!(state.open_tabs, vec![2, 1]);
        assert_eq!(state.files[2].content.as_deref(), Some("typed"));
        assert!(state.files[2].dirty);
        assert_eq!(state.files[1].content.as_deref(), Some("alpha"));
        assert!(state.files[1].pinned);
        assert_eq!(state.files[0].content, None);
    }

    #[test]
    fn merge_session_files_remaps_restored_tabs_by_path_into_reordered_table() {
        fn file(name: &str, content: Option<&str>, pinned: bool) -> FileEntry {
            FileEntry {
                full_path: PathBuf::from("/tmp/merge-test").join(name),
                path: name.to_string().into(),
                display_name: name.to_string().into(),
                language: open_deveco_core::LanguageId::ArkTs,
                content: content.map(|text| SharedString::from(text.to_owned())),
                dirty: false,
                pinned,
            }
        }
        let mut state = IdeState {
            files: vec![
                file("Extra.ets", None, false),
                file("A.ets", None, false),
                file("B.ets", None, false),
            ],
            ..Default::default()
        };
        let restored_files = vec![
            file("A.ets", Some("alpha"), true),
            file("B.ets", Some("beta"), false),
        ];
        let preserved = merge_session_files(&mut state, &restored_files, &[1, 0], Some(0));
        assert!(!preserved);
        assert_eq!(state.open_tabs, vec![2, 1]);
        assert_eq!(state.active_file_index, Some(1));
        assert_eq!(state.files[1].content.as_deref(), Some("alpha"));
        assert!(state.files[1].pinned);
        assert_eq!(state.files[2].content.as_deref(), Some("beta"));
        assert_eq!(state.files[0].content, None);
    }

    #[test]
    fn project_tree_actions_during_slow_session_restore_win_over_restored_tabs()
    -> Result<(), String> {
        use crate::services::{app_services, set_app_services};
        use open_deveco_core::AppServices;

        static CTX: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
        struct ClearCtx;
        impl Drop for ClearCtx {
            fn drop(&mut self) {
                *CTX.lock().unwrap() = None;
            }
        }

        #[component]
        fn SlowRestoreWorkspace() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            let root = CTX.lock().unwrap().clone().unwrap();
            open_project_async(vec![root]);
            view()
                .size_full()
                .flex_col()
                .child(crate::workspace::workspace_shell())
        }

        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        for (name, content) in [
            ("A.ets", "alpha"),
            ("B.ets", "beta"),
            ("C.ets", "gamma"),
            ("D.ets", "delta"),
            ("sub/E.ets", "epsilon"),
        ] {
            let path = root.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(path, content).unwrap();
        }
        let gate = Arc::new(RestoreGate::default());
        let _release = ReleaseGateOnDrop(gate.clone());
        let project = Arc::new(SlowProject {
            items: [(
                root.clone(),
                slow_project_items(&[
                    ("A.ets", false),
                    ("B.ets", false),
                    ("C.ets", false),
                    ("D.ets", false),
                    ("sub", true),
                    ("sub/E.ets", false),
                ]),
            )]
            .into_iter()
            .collect(),
            sessions: [(root.clone(), saved_session("A.ets"))]
                .into_iter()
                .collect(),
            gates: [(root.clone(), gate.clone())].into_iter().collect(),
        });
        let original = app_services();
        let _restore = RestoreServices(original.clone());
        set_app_services(AppServices {
            project: project.clone(),
            ..original
        });
        *CTX.lock().unwrap() = Some(root);
        let _clear = ClearCtx;

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SlowRestoreWorkspace>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1400.), px(928.));
        let mut ui = Headless::start(config).expect("workspace");
        let timeout = Duration::from_secs(1);
        ui.wait_for("id:project-node:A.ets")?;
        gate.wait_entered()?;
        assert!(!*gate.released.lock().unwrap());

        // Directories remain interactive while the saved session is still loading.
        ui.wait_for_gone("id:project-node:sub/E.ets", timeout)?;
        ui.press("id:project-node:sub")?;
        ui.wait_for("id:project-node:sub/E.ets")?;
        ui.press("id:project-node:sub")?;
        ui.wait_for_gone("id:project-node:sub/E.ets", timeout)?;

        // Click opens immediately while the session restore is pending.
        ui.press("id:project-node:B.ets")?;
        ui.wait_for("id:editor-tab-1")?;
        ui.wait_for("beta")?;
        // Keyboard preview replaces the unpinned preview tab consecutively.
        ui.press_key("down")?;
        ui.wait_for("id:editor-tab-2")?;
        ui.wait_for_gone("id:editor-tab-1", timeout)?;
        ui.wait_for("gamma")?;
        ui.press_key("down")?;
        ui.wait_for("id:editor-tab-3")?;
        ui.wait_for_gone("id:editor-tab-2", timeout)?;
        ui.wait_for("delta")?;

        // Double-click / open and edit the non-default file before restore finishes.
        ui.press("id:project-node:D.ets")?;
        ui.wait_for("id:editor-tab-3")?;
        ui.press("id:project-node:D.ets")?;
        ui.press_key("x")?;
        ui.wait_for("xdelta")?;

        gate.release();
        // The saved session restores A.ets as a background tab, but the user's
        // active dirty document and text stay intact.
        ui.wait_for("id:editor-tab-0")?;
        assert!(ui.screen().selected("id:editor-tab-3")?);
        assert!(!ui.screen().selected("id:editor-tab-0")?);
        ui.wait_for("xdelta")?;
        ui.wait_for_gone("beta", timeout)?;
        Ok(())
    }

    #[test]
    fn switching_projects_during_slow_session_restore_ignores_stale_restore() -> Result<(), String>
    {
        use crate::services::{app_services, set_app_services};
        use open_deveco_core::AppServices;

        static CTX: std::sync::Mutex<Option<(PathBuf, PathBuf)>> = std::sync::Mutex::new(None);
        struct ClearCtx;
        impl Drop for ClearCtx {
            fn drop(&mut self) {
                *CTX.lock().unwrap() = None;
            }
        }

        #[component]
        fn SwitchWorkspace() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
            crate::plugins::initialize();
            let (first, second) = CTX.lock().unwrap().clone().unwrap();
            open_project_async(vec![first]);
            view()
                .relative()
                .size_full()
                .flex_col()
                .child(crate::workspace::workspace_shell())
                .child(
                    view()
                        .absolute()
                        .top(px(4.))
                        .left(px(4.))
                        .z_index(999)
                        .child(
                            crate::controls::secondary_button("Switch Project", move || {
                                open_project_async(vec![second.clone()])
                            })
                            .test_id("switch-project"),
                        ),
                )
        }

        let dir_one = tempfile::tempdir().unwrap();
        let dir_two = tempfile::tempdir().unwrap();
        let root_one = open_deveco_core::path::normalize_workspace_path(dir_one.path());
        let root_two = open_deveco_core::path::normalize_workspace_path(dir_two.path());
        for (root, entries) in [
            (
                &root_one,
                [("First.ets", "alpha1"), ("Second.ets", "beta1")],
            ),
            (
                &root_two,
                [("Third.ets", "gamma2"), ("Fourth.ets", "delta2")],
            ),
        ] {
            for (name, content) in entries {
                std::fs::write(root.join(name), content).unwrap();
            }
        }
        let gate = Arc::new(RestoreGate::default());
        let _release = ReleaseGateOnDrop(gate.clone());
        let original = app_services();
        let _restore = RestoreServices(original.clone());
        let project = Arc::new(SlowProject {
            items: [
                (
                    root_one.clone(),
                    slow_project_items(&[("First.ets", false), ("Second.ets", false)]),
                ),
                (
                    root_two.clone(),
                    slow_project_items(&[("Third.ets", false), ("Fourth.ets", false)]),
                ),
            ]
            .into_iter()
            .collect(),
            sessions: [
                (root_one.clone(), saved_session("First.ets")),
                (root_two.clone(), saved_session("Third.ets")),
            ]
            .into_iter()
            .collect(),
            gates: [(root_one.clone(), gate.clone())].into_iter().collect(),
        });
        set_app_services(AppServices {
            project: project.clone(),
            ..original
        });
        *CTX.lock().unwrap() = Some((root_one.clone(), root_two.clone()));
        let _clear = ClearCtx;

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<SwitchWorkspace>());
        config.environment.os = Os::MacOs;
        config.viewport = Size::new(px(1400.), px(928.));
        let mut ui = Headless::start(config).expect("workspace");
        let timeout = Duration::from_secs(1);
        ui.wait_for("id:project-node:First.ets")?;
        gate.wait_entered()?;
        ui.press("id:project-node:Second.ets")?;
        ui.wait_for("id:editor-tab-1")?;
        ui.wait_for("beta1")?;

        ui.press("id:switch-project")?;
        ui.wait_for("id:project-node:Third.ets")?;
        ui.wait_for_gone("id:project-node:Second.ets", timeout)?;
        ui.wait_for("id:editor-tab-0")?;
        assert!(ui.screen().selected("id:editor-tab-0")?);
        ui.wait_for("gamma2")?;

        // Release the abandoned restore after switching; its stages must be ignored.
        gate.release();
        for _ in 0..6 {
            let _ = ui.next_change(Duration::from_millis(50));
        }
        assert!(ui.screen().selected("id:editor-tab-0")?);
        ui.wait_for("gamma2")?;
        ui.wait_for_gone("id:project-node:Second.ets", timeout)?;
        ui.wait_for_gone("id:project-node:First.ets", timeout)?;
        assert!(!ui.screen().matches("beta1")?);
        Ok(())
    }
}
