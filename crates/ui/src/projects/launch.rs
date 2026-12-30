//! Desktop requests use the same project owners and document navigation as
//! picker opens. A running workspace is never replaced by a forwarded path.
use super::*;
use std::{path::Path, sync::Mutex, time::Duration};

type Paths = Vec<(PathBuf, u32)>;
struct Requests {
    initial: Paths,
    next: Arc<dyn Fn() -> Option<Paths> + Send + Sync>,
}

static REQUESTS: Mutex<Option<Requests>> = Mutex::new(None);

/// Install the profile-scoped desktop launch and forwarding source once.
pub fn set_desktop_requests(
    initial: Vec<(PathBuf, u32)>,
    next: impl Fn() -> Option<Vec<(PathBuf, u32)>> + Send + Sync + 'static,
) {
    *REQUESTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(Requests {
        initial,
        next: Arc::new(next),
    });
}

fn root(path: &Path) -> PathBuf {
    if path.is_dir() {
        return path.to_owned();
    }
    let parent = path.parent().unwrap_or(path);
    parent
        .ancestors()
        .find(|p| {
            p.join("AppScope").is_dir() || p.join("hvigorw").is_file() || p.join(".git").exists()
        })
        .unwrap_or(parent)
        .to_owned()
}

fn group(paths: Paths) -> Vec<(PathBuf, Paths)> {
    let mut groups: Vec<(PathBuf, Paths)> = Vec::new();
    for (file, line) in paths {
        let folder = root(&file);
        let target = match groups.iter().position(|(r, _)| *r == folder) {
            Some(i) => i,
            None => {
                groups.push((folder, Vec::new()));
                groups.len() - 1
            }
        };
        if file.is_file() {
            groups[target].1.push((file, line));
        }
    }
    groups
}

pub(super) fn documents(files: Paths) {
    store::request_open_locations(files);
}

fn deliver(paths: Paths) {
    if paths.is_empty() {
        let active = global::<Focused>().get_untracked().0;
        visit(|id, w| {
            if id == active {
                w.focus();
            }
        });
        return;
    }
    for (root, files) in group(paths) {
        let mut found = false;
        visit(|_, w| {
            if !found
                && store::current_screen() == AppScreen::Workspace
                && (store::current_project_root() == root
                    || (!files.is_empty()
                        && store::workspace_folders()
                            .iter()
                            .any(|folder| root.starts_with(folder))))
            {
                documents(files.clone());
                w.focus();
                found = true;
            }
        });
        if !found {
            visit(|id, w| {
                if !found
                    && !super::trust_pending_for(id)
                    && store::current_screen() == AppScreen::Welcome
                {
                    super::deliver_welcome(id, root.clone(), files.clone());
                    w.focus();
                    found = true;
                }
            });
        }
        if !found {
            add_window(vec![root], files);
        }
    }
}

pub(super) fn install() {
    let Some(requests) = REQUESTS.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return;
    };
    let mut windows = Vec::new();
    if requests.initial.is_empty() {
        let prefs = settings();
        if prefs.reopen_last_projects {
            for mut folders in prefs.last_projects {
                folders.retain(|p| p.is_absolute() && p.is_dir());
                if !folders.is_empty() {
                    windows.push((folders, Vec::new()));
                }
            }
        }
    } else {
        windows.extend(
            group(requests.initial)
                .into_iter()
                .map(|(root, files)| (vec![root], files)),
        );
    }
    if !windows.is_empty() {
        global::<Windows>().update(|s| {
            s.next = windows.len() as u64;
            s.windows = windows
                .into_iter()
                .enumerate()
                .map(|(i, (folders, files))| ProjectWindow {
                    id: WorkspaceId(i as u64),
                    folders,
                    files,
                    detached_from: None,
                    open: None,
                })
                .collect();
        });
    }
    let _timer = set_interval(Duration::from_millis(500), move || {
        if let Some(paths) = (requests.next)() {
            deliver(paths);
        }
    });
    spawn(async {
        loop {
            let files = next_open_files().await;
            if files.is_empty() {
                break;
            }
            deliver(files.into_iter().map(|path| (path, 1)).collect());
        }
    });
}

pub(super) fn remember() {
    if !settings().reopen_last_projects {
        return;
    }
    let mut previous = Vec::new();
    visit(|id, _| {
        if !crate::projects::is_detached_window() && store::current_screen() == AppScreen::Workspace
        {
            previous.push((id.0, store::workspace_folders()));
        }
    });
    previous.sort_by_key(|(id, _)| *id);
    if !previous.is_empty()
        && let Err(error) = try_edit_settings(|prefs| {
            prefs.last_projects = previous.into_iter().map(|(_, folders)| folders).collect()
        })
    {
        log::warn!("Could not save project windows: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;
    use open_deveco_core::{
        AppServices, CoreResult, IdePreferences, LanguageId, ProjectInfo, ProjectService,
        ProjectTreeItem, ToolchainSettings, WorkspaceSession, WorkspaceTab,
    };
    use std::collections::HashMap;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct FakeProject {
        roots: HashMap<PathBuf, Vec<String>>,
        sessions: HashMap<PathBuf, WorkspaceSession>,
        preferences: Arc<Mutex<IdePreferences>>,
    }

    impl FakeProject {
        fn root(mut self, root: &str, entries: &[&str]) -> Self {
            self.roots.insert(
                PathBuf::from(root),
                entries.iter().map(|entry| (*entry).to_owned()).collect(),
            );
            self
        }

        fn session(mut self, root: &str, session: WorkspaceSession) -> Self {
            self.sessions.insert(PathBuf::from(root), session);
            self
        }
    }

    fn item(relative_path: String) -> ProjectTreeItem {
        ProjectTreeItem {
            name: relative_path
                .rsplit('/')
                .next()
                .unwrap_or(&relative_path)
                .into(),
            parent_relative_path: relative_path
                .rsplit_once('/')
                .map(|(parent, _)| parent.to_owned()),
            depth: relative_path.matches('/').count(),
            relative_path,
            is_dir: false,
            language: Some(LanguageId::ArkTs),
            directory_role: None,
            module_kind: None,
            modified_ms: None,
        }
    }

    impl ProjectService for FakeProject {
        fn name(&self) -> &'static str {
            "launch-test-project"
        }

        fn detect_project(&self, workspace_root: &Path) -> CoreResult<ProjectInfo> {
            Ok(ProjectInfo {
                arkui_x: None,
                name: "launch-test".into(),
                root: workspace_root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }

        fn list_recent_projects(&self) -> CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }

        fn save_recent_project(&self, _: &ProjectInfo) -> CoreResult<()> {
            Ok(())
        }

        fn list_project_files(&self, workspace_root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
            Ok(self
                .roots
                .get(workspace_root)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(item)
                .collect())
        }

        fn read_project_file(&self, _: &Path) -> CoreResult<String> {
            Ok((1..=20)
                .map(|line| format!("line {line}"))
                .collect::<Vec<_>>()
                .join("\n"))
        }

        fn write_project_file(&self, _: &Path, _: &str) -> CoreResult<()> {
            Ok(())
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

        fn index_resources(&self, _: &Path) -> CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }

        fn extract_outline(
            &self,
            _: &Path,
            _: &str,
        ) -> CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }

        fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }

        fn save_toolchain_settings(&self, _: &ToolchainSettings) -> CoreResult<()> {
            Ok(())
        }

        fn load_workspace_session(&self, root: &Path) -> CoreResult<Option<WorkspaceSession>> {
            Ok(self.sessions.get(root).cloned())
        }

        fn save_workspace_session(&self, _: &Path, _: &WorkspaceSession) -> CoreResult<()> {
            Ok(())
        }

        fn load_preferences(&self) -> CoreResult<IdePreferences> {
            Ok(self
                .preferences
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone())
        }

        fn save_preferences(&self, prefs: &IdePreferences) -> CoreResult<()> {
            *self.preferences.lock().unwrap_or_else(|e| e.into_inner()) = prefs.clone();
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

        fn save_log_level(&self, _: open_deveco_core::LogRecordLevel) -> CoreResult<()> {
            Ok(())
        }

        fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
            Ok(ToolchainSettings::default())
        }

        fn watch_workspace(&self, _: &Path) -> CoreResult<()> {
            Ok(())
        }

        fn take_workspace_changed(&self) -> bool {
            false
        }

        fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
    }

    struct InstalledServices {
        previous: AppServices,
    }

    impl InstalledServices {
        fn new(project: FakeProject) -> Self {
            let previous = crate::services::default_services();
            let mut services = crate::services::test_services();
            services.project = Arc::new(project);
            crate::services::set_app_services(services);
            Self { previous }
        }
    }

    impl Drop for InstalledServices {
        fn drop(&mut self) {
            crate::services::set_app_services(self.previous.clone());
        }
    }

    fn init_ui() {
        crate::projects::test_scope();
        crate::projects::test_focus_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
    }

    fn summary(tag: &str, root: &Path) -> String {
        let rel = |path: PathBuf| {
            path.strip_prefix(root)
                .unwrap_or(&path)
                .display()
                .to_string()
        };
        let active = store::active_file_path().map(rel).unwrap_or_default();
        let (line, column) = store::editor_cursor_pos();
        let mut tabs: Vec<String> = store::open_tabs()
            .into_iter()
            .filter_map(store::tab_file_path)
            .map(rel)
            .collect();
        tabs.sort();
        format!(
            "{tag} screen={:?} active={active} cursor={line}:{column} jump={:?} tabs={}",
            store::current_screen(),
            store::pending_jump_target(),
            tabs.join(",")
        )
    }

    const COLD_ROOT: &str = "/launch/cold";
    const COLD_EXPECTED: &str = "cold screen=Workspace active=entry/src/ShoppingCartModel.ets cursor=4:1 jump=Some((3, 0)) tabs=entry/src/Index.ets,entry/src/ShoppingCartModel.ets";

    #[component]
    fn ColdStartHarness() -> impl IntoElement {
        init_ui();
        let root = PathBuf::from(COLD_ROOT);
        store::open_project_async(vec![root.clone()]);
        documents(vec![(root.join("entry/src/ShoppingCartModel.ets"), 4)]);
        view()
            .size_full()
            .child(text(move || summary("cold", &root)))
    }

    #[test]
    fn cold_start_cli_file_opens_after_async_session_restore() -> Result<(), String> {
        let _services = InstalledServices::new(FakeProject::default().root(
            COLD_ROOT,
            &["entry/src/Index.ets", "entry/src/ShoppingCartModel.ets"],
        ));
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            ColdStartHarness,
        >()))
        .unwrap();
        app.wait_for(COLD_EXPECTED)
    }

    const RESTORE_ROOT: &str = "/launch/restore";
    const RESTORE_EXPECTED: &str = "restore screen=Workspace active=entry/src/Target.ets cursor=7:1 jump=Some((6, 0)) tabs=entry/src/Old.ets,entry/src/Target.ets";

    #[component]
    fn RestoreDifferentSessionHarness() -> impl IntoElement {
        init_ui();
        let root = PathBuf::from(RESTORE_ROOT);
        store::open_project_async(vec![root.clone()]);
        documents(vec![(root.join("entry/src/Target.ets"), 7)]);
        view()
            .size_full()
            .child(text(move || summary("restore", &root)))
    }

    #[test]
    fn explicit_open_overrides_a_different_restored_session() -> Result<(), String> {
        let _services = InstalledServices::new(
            FakeProject::default()
                .root(
                    RESTORE_ROOT,
                    &[
                        "entry/src/Index.ets",
                        "entry/src/Old.ets",
                        "entry/src/Target.ets",
                    ],
                )
                .session(
                    RESTORE_ROOT,
                    WorkspaceSession {
                        tabs: vec![WorkspaceTab {
                            path: PathBuf::from("entry/src/Old.ets"),
                            pinned: false,
                        }],
                        active: Some(PathBuf::from("entry/src/Old.ets")),
                        cursor: Some((2, 3)),
                        ..Default::default()
                    },
                ),
        );
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            RestoreDifferentSessionHarness,
        >()))
        .unwrap();
        app.wait_for(RESTORE_EXPECTED)
    }

    const MULTI_ROOT: &str = "/launch/multi";
    const MULTI_EXPECTED: &str = "multi screen=Workspace active=entry/src/Second.ets cursor=5:1 jump=Some((4, 0)) tabs=entry/src/First.ets,entry/src/Index.ets,entry/src/Second.ets";

    #[component]
    fn MultipleFilesHarness() -> impl IntoElement {
        init_ui();
        let root = PathBuf::from(MULTI_ROOT);
        store::open_project_async(vec![root.clone()]);
        documents(vec![
            (root.join("entry/src/First.ets"), 2),
            (root.join("entry/src/Second.ets"), 5),
        ]);
        view()
            .size_full()
            .child(text(move || summary("multi", &root)))
    }

    #[test]
    fn multiple_file_arguments_in_one_project_open_in_order() -> Result<(), String> {
        let _services = InstalledServices::new(FakeProject::default().root(
            MULTI_ROOT,
            &[
                "entry/src/Index.ets",
                "entry/src/First.ets",
                "entry/src/Second.ets",
            ],
        ));
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            MultipleFilesHarness,
        >()))
        .unwrap();
        app.wait_for(MULTI_EXPECTED)
    }

    const SAME_ROOT: &str = "/launch/same";
    const SAME_EXPECTED: &str = "same screen=Workspace active=entry/src/Same.ets cursor=5:1 jump=Some((4, 0)) tabs=entry/src/Index.ets,entry/src/Same.ets";

    #[component]
    fn SameFileNewLineHarness() -> impl IntoElement {
        init_ui();
        let root = PathBuf::from(SAME_ROOT);
        store::open_project_async(vec![root.clone()]);
        documents(vec![
            (root.join("entry/src/Same.ets"), 2),
            (root.join("entry/src/Same.ets"), 5),
        ]);
        view()
            .size_full()
            .child(text(move || summary("same", &root)))
    }

    #[test]
    fn repeated_file_argument_applies_the_last_line_in_one_tab() -> Result<(), String> {
        let _services = InstalledServices::new(
            FakeProject::default().root(SAME_ROOT, &["entry/src/Index.ets", "entry/src/Same.ets"]),
        );
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            SameFileNewLineHarness,
        >()))
        .unwrap();
        app.wait_for(SAME_EXPECTED)
    }

    static FORWARD_WINDOWS: Mutex<Vec<WindowSnapshot>> = Mutex::new(Vec::new());
    static FORWARD_PATHS: Mutex<Option<(PathBuf, PathBuf)>> = Mutex::new(None);
    static FORWARD_SEEDED: AtomicBool = AtomicBool::new(false);
    static FORWARD_DELIVERED: AtomicBool = AtomicBool::new(false);

    #[derive(Clone, Debug)]
    struct WindowSnapshot {
        id: u64,
        workspace: bool,
        root: PathBuf,
        active: Option<PathBuf>,
        cursor: (u32, u32),
        tabs: Vec<PathBuf>,
    }

    fn window_snapshots() -> Vec<WindowSnapshot> {
        let mut windows = Vec::new();
        visit(|id, _| {
            windows.push(WindowSnapshot {
                id: id.0,
                workspace: store::current_screen() == AppScreen::Workspace,
                root: store::current_project_root(),
                active: store::active_file_path(),
                cursor: store::editor_cursor_pos(),
                tabs: store::open_tabs()
                    .into_iter()
                    .filter_map(store::tab_file_path)
                    .collect(),
            });
        });
        windows.sort_by_key(|window| window.id);
        windows
    }

    #[component]
    fn ForwardToNewWindowHarness() -> impl IntoElement {
        let (root_a, root_b) = FORWARD_PATHS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .expect("forwarding roots");
        if !FORWARD_SEEDED.swap(true, Ordering::SeqCst) {
            crate::store::trust::trust_for_test(&root_a);
            crate::store::trust::trust_for_test(&root_b);
            global::<Windows>().update(|s| {
                s.next = 1;
                s.windows = vec![ProjectWindow {
                    id: WorkspaceId(0),
                    folders: vec![root_a.clone()],
                    files: Vec::new(),
                    detached_from: None,
                    open: None,
                }];
            });
            let _timer = set_interval(Duration::from_millis(16), move || {
                let windows = window_snapshots();
                let ready = windows.iter().any(|window| {
                    window.id == 0
                        && window.workspace
                        && window.root == root_a
                        && window.active.is_some()
                });
                if ready && !FORWARD_DELIVERED.swap(true, Ordering::SeqCst) {
                    deliver(vec![(root_b.join("entry/src/Forwarded.ets"), 4)]);
                }
                *FORWARD_WINDOWS.lock().unwrap_or_else(|e| e.into_inner()) = windows;
            });
        }
        desktop()
    }

    #[test]
    fn forwarded_file_opens_in_a_new_window_after_its_restore() -> Result<(), String> {
        let tmp = tempfile::tempdir().expect("temp project root");
        let root_a = tmp.path().join("project-a");
        let root_b = tmp.path().join("project-b");
        for root in [&root_a, &root_b] {
            std::fs::create_dir_all(root.join("AppScope")).unwrap();
            std::fs::create_dir_all(root.join("entry/src")).unwrap();
        }
        std::fs::write(root_b.join("entry/src/Forwarded.ets"), "line 1\n").unwrap();
        std::fs::write(root_a.join("entry/src/Existing.ets"), "line 1\n").unwrap();
        let _services = InstalledServices::new(
            FakeProject::default()
                .root(root_a.to_str().unwrap(), &["entry/src/Existing.ets"])
                .root(root_b.to_str().unwrap(), &["entry/src/Forwarded.ets"]),
        );
        *FORWARD_PATHS.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((root_a.clone(), root_b.clone()));
        *FORWARD_WINDOWS.lock().unwrap_or_else(|e| e.into_inner()) = Vec::new();
        FORWARD_SEEDED.store(false, Ordering::SeqCst);
        FORWARD_DELIVERED.store(false, Ordering::SeqCst);
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            ForwardToNewWindowHarness,
        >()))
        .unwrap();
        let expected_active = root_b.join("entry/src/Forwarded.ets");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let windows = FORWARD_WINDOWS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if let Some(window) = windows.iter().find(|window| window.id == 1) {
                assert!(window.workspace, "{windows:?}");
                if window.root == root_b
                    && window.active.as_deref() == Some(expected_active.as_path())
                    && window.cursor == (4, 1)
                    && window.tabs.contains(&expected_active)
                {
                    return Ok(());
                }
            }
            if Instant::now() >= deadline {
                return Err(format!("forwarded window did not restore: {windows:?}"));
            }
            app.wait(Duration::from_millis(20))?;
        }
    }
}
