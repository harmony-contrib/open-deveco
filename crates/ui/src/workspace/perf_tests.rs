//! Headless coverage for continuous workbench interaction scheduling and
//! invalidation scope (issue #966), complementing the real-window harness in
//! `scripts/perf/acceptance.py`.

use super::workspace_shell;
use crate::i18n::LanguageOption;
use crate::store::{self, BottomTab};
use nsh_core::geometry::{point, px};
use nsh_core::platform::Os;
use nsh_core::prelude::*;
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use open_deveco_core::{
    AppServices, CoreResult, LogRecordLevel, OutlineSymbol, ProjectInfo, ProjectService,
    ProjectTreeItem, RecentProjectRecord, ResourceEntry, ToolchainSettings,
};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

const EDITOR_REL: &str = "entry/src/main/ets/pages/EditorLarge.ets";

#[derive(Clone)]
struct PerfCtx {
    root: PathBuf,
    initial: String,
    updated: String,
    project: Arc<PerfProject>,
    safe_mode: bool,
}

static PERF_CTX: Mutex<Option<PerfCtx>> = Mutex::new(None);

struct ResetCtx;

impl Drop for ResetCtx {
    fn drop(&mut self) {
        *PERF_CTX.lock().unwrap_or_else(|error| error.into_inner()) = None;
    }
}

struct RestoreServices(AppServices);

impl Drop for RestoreServices {
    fn drop(&mut self) {
        crate::services::set_app_services(self.0.clone());
    }
}

struct PerfProject {
    base: Arc<dyn ProjectService>,
    list_calls: AtomicUsize,
    changes: Mutex<Option<Vec<PathBuf>>>,
}

impl PerfProject {
    fn new(base: Arc<dyn ProjectService>) -> Self {
        Self {
            base,
            list_calls: AtomicUsize::new(0),
            changes: Mutex::new(None),
        }
    }

    fn list_calls(&self) -> usize {
        self.list_calls.load(Ordering::SeqCst)
    }
}

impl ProjectService for PerfProject {
    fn name(&self) -> &'static str {
        "perf-acceptance-project"
    }

    fn detect_project(&self, workspace_root: &Path) -> CoreResult<ProjectInfo> {
        self.base.detect_project(workspace_root)
    }

    fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
        self.base.list_recent_projects()
    }

    fn save_recent_project(&self, project: &ProjectInfo) -> CoreResult<()> {
        self.base.save_recent_project(project)
    }

    fn list_project_files(&self, workspace_root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
        self.list_calls.fetch_add(1, Ordering::SeqCst);
        self.base.list_project_files(workspace_root)
    }

    fn read_project_file(&self, file_path: &Path) -> CoreResult<String> {
        std::fs::read_to_string(file_path)
            .map_err(|error| open_deveco_core::CoreError::InvalidInput(error.to_string()))
    }

    fn write_project_file(&self, file_path: &Path, content: &str) -> CoreResult<()> {
        self.base.write_project_file(file_path, content)
    }

    fn rename_project_file(&self, old_path: &Path, new_path: &Path) -> CoreResult<()> {
        self.base.rename_project_file(old_path, new_path)
    }

    fn create_project_entry(
        &self,
        workspace_root: &Path,
        relative_path: &Path,
        is_dir: bool,
    ) -> CoreResult<()> {
        self.base
            .create_project_entry(workspace_root, relative_path, is_dir)
    }

    fn delete_project_entry(&self, workspace_root: &Path, relative_path: &Path) -> CoreResult<()> {
        self.base
            .delete_project_entry(workspace_root, relative_path)
    }

    fn resolve_resource(
        &self,
        workspace_root: &Path,
        expression: &str,
    ) -> CoreResult<Option<String>> {
        self.base.resolve_resource(workspace_root, expression)
    }

    fn index_resources(&self, workspace_root: &Path) -> CoreResult<Vec<ResourceEntry>> {
        self.base.index_resources(workspace_root)
    }

    fn extract_outline(&self, file_path: &Path, content: &str) -> CoreResult<Vec<OutlineSymbol>> {
        self.base.extract_outline(file_path, content)
    }

    fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        self.base.load_toolchain_settings()
    }

    fn save_toolchain_settings(&self, settings: &ToolchainSettings) -> CoreResult<()> {
        self.base.save_toolchain_settings(settings)
    }

    fn load_ui_locale(&self) -> CoreResult<Option<String>> {
        self.base.load_ui_locale()
    }

    fn save_ui_locale(&self, locale: Option<&str>) -> CoreResult<()> {
        self.base.save_ui_locale(locale)
    }

    fn load_log_level(&self) -> CoreResult<Option<String>> {
        self.base.load_log_level()
    }

    fn save_log_level(&self, level: LogRecordLevel) -> CoreResult<()> {
        self.base.save_log_level(level)
    }

    fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        self.base.detect_toolchain_settings()
    }

    fn watch_workspace(&self, _workspace_root: &Path) -> CoreResult<()> {
        Ok(())
    }

    fn take_workspace_changed(&self) -> bool {
        self.changes.lock().unwrap().is_some()
    }

    fn take_workspace_changes(&self) -> Option<Vec<PathBuf>> {
        self.changes.lock().unwrap().take()
    }
}

struct PerfTest {
    app: Headless,
    project: Arc<PerfProject>,
    _restore: RestoreServices,
    _ctx: ResetCtx,
    _dir: tempfile::TempDir,
}

fn setup_perf(initial: String, updated: String, safe_mode: bool) -> Result<PerfTest, String> {
    let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
    let root = open_deveco_core::path::normalize_workspace_path(dir.path());
    let editor_path = root.join(EDITOR_REL);
    if let Some(parent) = editor_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(&editor_path, &initial).map_err(|error| error.to_string())?;
    let old = crate::services::app_services();
    let base = crate::services::test_services();
    let project = Arc::new(PerfProject::new(base.project.clone()));
    let mut services = old.clone();
    services.project = project.clone();
    crate::services::set_app_services(services);
    let restore = RestoreServices(old);
    *PERF_CTX.lock().unwrap() = Some(PerfCtx {
        root,
        initial: initial.clone(),
        updated,
        project: project.clone(),
        safe_mode,
    });
    let reset = ResetCtx;
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<PerfHarness>());
    config.environment.os = Os::Linux;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    config.viewport = Size::new(px(1400.), px(900.));
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    let app = Headless::start(config).map_err(|error| error.to_string())?;
    Ok(PerfTest {
        app,
        project,
        _restore: restore,
        _ctx: reset,
        _dir: dir,
    })
}

#[component]
fn PerfHarness() -> impl IntoElement {
    crate::projects::test_scope();
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(LanguageOption::En);
    crate::plugins::initialize();
    crate::workbench::apply_keymap(Default::default());
    crate::workbench::bind(false);
    store::set_ui_language(LanguageOption::En);
    let ctx = PERF_CTX
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
        .expect("perf test context");
    store::seed_perf_workspace(ctx.root.clone(), 160, &ctx.initial, ctx.safe_mode);
    store::dock::ensure_tool(BottomTab::Problems);
    let _plugin_poll = set_interval(Duration::from_millis(100), crate::plugins::poll_host_events);
    let _emulator_poll = set_interval(Duration::from_millis(400), store::emulator::poll);
    let change_ctx = ctx.clone();
    view()
        .size_full()
        .flex_col()
        .child(crate::theme::display::attach())
        .child(
            view()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(workspace_shell()),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(text(|| {
                    format!("perf-len={}", store::active_content().len())
                }))
                .child(text(|| {
                    format!(
                        "perf-marker={}",
                        store::active_content().contains("watcher_refresh_marker")
                    )
                }))
                .child(crate::controls::secondary_button(
                    "Apply Watcher Change",
                    move || {
                        let path = change_ctx.root.join(EDITOR_REL);
                        std::fs::write(&path, &change_ctx.updated).unwrap();
                        *change_ctx.project.changes.lock().unwrap() = Some(vec![path]);
                        store::poll_workspace_fs_changes();
                    },
                )),
        )
        .child(crate::plugins::plugin_window())
}

fn find_bottom_horizontal_splitter(app: &Headless) -> Result<String, String> {
    let screen = app.screen();
    for index in 0..screen.count("role:adjustable")? {
        let selector = format!("role:adjustable >> nth={index}");
        let Some(handle) = screen.layout(&selector)? else {
            continue;
        };
        let bounds = handle.bounds;
        if bounds.size.height < px(20.) && bounds.size.width > px(100.) {
            return Ok(selector);
        }
    }
    Err("missing horizontal bottom splitter".into())
}

const EDITOR_LINES: usize = 1200;

fn editor_fixture() -> (String, String) {
    let initial = (0..EDITOR_LINES)
        .map(|line| format!("const value_{line:05}: number = {line};"))
        .collect::<Vec<_>>()
        .join("\n");
    let updated = format!("{initial}\nconst watcher_refresh_marker = 1;");
    (initial, updated)
}

#[test]
fn idle_workspace_does_not_redraw_for_periodic_polling_timers() -> Result<(), String> {
    for safe_mode in [false, true] {
        let (initial, updated) = editor_fixture();
        let mut test = setup_perf(initial, updated, safe_mode)?;
        test.app.wait_for("id:workspace-editor")?;
        test.app.wait_for("id:project-tree-scroll")?;

        // Let initial queries and the periodic workspace timers finish, then
        // measure an idle interval spanning several 120ms/500ms timer ticks.
        test.app.run_for(Duration::from_millis(1000))?;
        std::thread::sleep(Duration::from_millis(150));
        test.app.run_for(Duration::from_millis(200))?;
        let before = test.app.work_counts()?;
        test.app.run_for(Duration::from_millis(1500))?;
        std::thread::sleep(Duration::from_millis(80));
        test.app.run_for(Duration::from_millis(20))?;
        let after = test.app.work_counts()?;
        let delta = after.since(before);
        assert_eq!(
            delta.commits, 0,
            "idle workbench (safe_mode={safe_mode}) committed changes while only polling timers ran: {delta:?}"
        );
    }
    Ok(())
}

#[test]
fn continuous_scroll_tree_splitter_and_watcher_refresh_stay_scoped() -> Result<(), String> {
    let (initial, updated) = editor_fixture();
    let initial_len = initial.len();
    let mut test = setup_perf(initial, updated, false)?;
    test.app.wait_for("id:workspace-editor")?;
    test.app.wait_for("id:project-tree-scroll")?;
    test.app.wait_for("id:workspace-dock")?;
    test.app.run_for(Duration::from_millis(1200))?;

    // Continuous editor scrolling must not bind project-tree list cells.
    let before_editor = test.app.work_counts()?;
    for _ in 0..4 {
        test.app.scroll("id:workspace-editor", px(160.))?;
    }
    let after_editor = test.app.work_counts()?;
    assert_eq!(
        after_editor.since(before_editor).list_binds,
        0,
        "editor scrolling rebuilt the project tree list"
    );

    // Project-tree scrolling keeps the editor mounted and unchanged.
    let editor_bounds = test
        .app
        .screen()
        .layout("id:workspace-editor")?
        .ok_or_else(|| "missing editor after initial render".to_owned())?
        .bounds;
    let content_before_tree = format!("perf-len={initial_len}");
    assert!(test.app.screen().shows(&content_before_tree));
    for _ in 0..4 {
        test.app.scroll("id:project-tree-scroll", px(240.))?;
    }
    assert!(test.app.screen().shows(&content_before_tree));
    assert_eq!(
        test.app
            .screen()
            .layout("id:workspace-editor")?
            .map(|layout| layout.bounds),
        Some(editor_bounds),
        "project-tree scrolling moved or remounted the editor"
    );

    // Dragging the splitter is live layout work; the editor buffer and
    // selection stay intact instead of remounting.
    let splitter = find_bottom_horizontal_splitter(&test.app)?;
    for step in 0..4_usize {
        let delta = if step.is_multiple_of(2) {
            px(-24.)
        } else {
            px(24.)
        };
        test.app
            .drag(&splitter, point(px(0.), delta), Default::default())?;
    }
    assert!(test.app.screen().shows(&content_before_tree));
    assert!(test.app.screen().layout("id:workspace-editor")?.is_some());

    // A single-file watcher change during scrolling remains incremental.
    let list_before = test.project.list_calls();
    for _ in 0..3 {
        test.app.scroll("id:workspace-editor", px(120.))?;
    }
    test.app.press("Apply Watcher Change")?;
    test.app.wait_for("perf-marker=true")?;
    assert_eq!(
        test.project.list_calls(),
        list_before,
        "single-file watcher refresh enumerated the workspace"
    );
    // Scrolling still works after the async refresh commit.
    for _ in 0..3 {
        test.app.scroll("id:workspace-editor", px(120.))?;
    }
    assert!(test.app.screen().layout("id:workspace-editor")?.is_some());
    Ok(())
}
