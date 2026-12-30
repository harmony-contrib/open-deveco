use super::*;
use crate::services::{app_services, set_app_services};
use nsh_engine::{EngineConfig, Size};
use nsh_testing::Headless;
use open_deveco_core::{
    AppServices, CoreResult, Diagnostic, LanguageId, LogRecordLevel, ProjectInfo, ProjectService,
    ProjectTreeItem, RecentProjectRecord, ResourceEntry, ToolchainSettings,
};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlockPoint {
    ScanFiles,
    IndexResources,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ProbeEvent {
    Configure(PathBuf),
    Product(PathBuf, String),
    Resources(Vec<String>),
    Watch(Vec<PathBuf>),
    Open(PathBuf),
    Shutdown,
    SaveRecent(PathBuf),
}

#[derive(Default)]
struct ProbeState {
    events: Vec<ProbeEvent>,
    block: Option<(BlockPoint, PathBuf)>,
    blocked_entered: bool,
    blocked_released: bool,
    blocked_returned: bool,
}

#[derive(Default)]
struct LoadProbe {
    state: Mutex<ProbeState>,
    gate: Condvar,
}

impl LoadProbe {
    fn block(&self, point: BlockPoint, root: &Path) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.block = Some((point, root.to_path_buf()));
        state.blocked_entered = false;
        state.blocked_released = false;
        state.blocked_returned = false;
    }

    fn record(&self, event: ProbeEvent) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .events
            .push(event);
    }

    fn maybe_block(&self, point: BlockPoint, root: &Path) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let blocks = matches!(
            state.block.as_ref(),
            Some((blocked_point, blocked_root))
                if *blocked_point == point && blocked_root == root
        );
        if !blocks {
            return;
        }
        state.blocked_entered = true;
        self.gate.notify_all();
        while !state.blocked_released {
            state = self.gate.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        state.block = None;
        state.blocked_returned = true;
        self.gate.notify_all();
    }

    fn entered(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .blocked_entered
    }

    fn returned(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .blocked_returned
    }

    fn release(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.blocked_released = true;
        self.gate.notify_all();
    }

    fn events(&self) -> Vec<ProbeEvent> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .events
            .clone()
    }
}

fn resource_name(root: &Path) -> String {
    format!(
        "res-{}",
        root.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("root")
    )
}

struct ProbeProject {
    probe: Arc<LoadProbe>,
}

impl ProjectService for ProbeProject {
    fn name(&self) -> &'static str {
        "stale-load-test-project"
    }

    fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
        Ok(ProjectInfo {
            arkui_x: None,
            name: root
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("project")
                .to_owned(),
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

    fn save_recent_project(&self, project: &ProjectInfo) -> CoreResult<()> {
        self.probe
            .record(ProbeEvent::SaveRecent(project.root.clone()));
        Ok(())
    }

    fn list_project_files(&self, root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
        self.probe.maybe_block(BlockPoint::ScanFiles, root);
        Ok(Vec::new())
    }

    fn read_project_file(&self, _: &Path) -> CoreResult<String> {
        Ok(String::new())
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

    fn index_resources(&self, root: &Path) -> CoreResult<Vec<ResourceEntry>> {
        self.probe.maybe_block(BlockPoint::IndexResources, root);
        Ok(vec![ResourceEntry {
            module_name: "entry".into(),
            kind: "string".into(),
            name: resource_name(root),
            resource_expr: "$r('app.string.name')".into(),
            value: "value".into(),
            qualifier: "base".into(),
            file_path: root.join("entry/src/main/resources/base/element/string.json"),
            line: 1,
        }])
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

    fn watch_folders(&self, folders: &[PathBuf]) -> CoreResult<()> {
        self.probe.record(ProbeEvent::Watch(folders.to_vec()));
        Ok(())
    }

    fn take_workspace_changed(&self) -> bool {
        false
    }

    fn resolve_resource(&self, _: &Path, _: &str) -> CoreResult<Option<String>> {
        Ok(None)
    }
}

struct ProbeLsp {
    probe: Arc<LoadProbe>,
}

impl open_deveco_core::LspService for ProbeLsp {
    fn name(&self) -> &'static str {
        "stale-load-test-lsp"
    }

    fn configure_workspace(&self, root: &Path, _: &ToolchainSettings) {
        self.probe.record(ProbeEvent::Configure(root.to_path_buf()));
    }

    fn set_workspace_product(&self, root: &Path, product: &str) {
        self.probe
            .record(ProbeEvent::Product(root.to_path_buf(), product.to_owned()));
    }

    fn update_resource_index(&self, entries: Vec<ResourceEntry>) {
        self.probe.record(ProbeEvent::Resources(
            entries.into_iter().map(|entry| entry.name).collect(),
        ));
    }

    fn open_document(&self, path: &Path, _: LanguageId, _: &str) -> CoreResult<()> {
        self.probe.record(ProbeEvent::Open(path.to_path_buf()));
        Ok(())
    }

    fn lint_document(&self, _: &Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
        Ok(Vec::new())
    }

    fn format_document(&self, _: &Path, content: &str) -> CoreResult<String> {
        Ok(content.to_owned())
    }

    fn shutdown(&self) -> CoreResult<()> {
        self.probe.record(ProbeEvent::Shutdown);
        Ok(())
    }
}

fn probe_services(base: &AppServices, probe: &Arc<LoadProbe>) -> AppServices {
    AppServices {
        project: Arc::new(ProbeProject {
            probe: probe.clone(),
        }),
        lsp: Arc::new(ProbeLsp {
            probe: probe.clone(),
        }),
        ..base.clone()
    }
}

struct RestoreServices(AppServices);

impl Drop for RestoreServices {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}

fn create_root(holder: &Path, name: &str) -> PathBuf {
    let path = holder.join(name);
    std::fs::create_dir_all(&path).unwrap();
    open_deveco_core::path::normalize_workspace_path(&path)
}

fn start_single_window() -> Result<Headless, String> {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<SingleWindowLoadHarness>());
    config.viewport = Size::new(px(900.), px(600.));
    Headless::start(config).map_err(|error| error.to_string())
}

fn pump_until(app: &mut Headless, mut condition: impl FnMut() -> bool) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        if Instant::now() >= deadline {
            return Err("timed out waiting for project load barrier".into());
        }
        let _ = app.next_change(Duration::from_millis(10));
    }
    Ok(())
}

fn release_gate(app: &mut Headless, probe: &LoadProbe) -> Result<(), String> {
    probe.release();
    pump_until(app, || probe.returned())?;
    // Let the stale worker run its cancelled generations and let any queued
    // UI stages drain before asserting the final shared service state.
    std::thread::sleep(Duration::from_millis(100));
    let _ = app.next_change(Duration::from_millis(20));
    Ok(())
}

fn configure_roots(events: &[ProbeEvent]) -> Vec<PathBuf> {
    events
        .iter()
        .filter_map(|event| match event {
            ProbeEvent::Configure(root) => Some(root.clone()),
            _ => None,
        })
        .collect()
}

fn product_roots(events: &[ProbeEvent]) -> Vec<(PathBuf, String)> {
    events
        .iter()
        .filter_map(|event| match event {
            ProbeEvent::Product(root, product) => Some((root.clone(), product.clone())),
            _ => None,
        })
        .collect()
}

fn resource_updates(events: &[ProbeEvent]) -> Vec<Vec<String>> {
    events
        .iter()
        .filter_map(|event| match event {
            ProbeEvent::Resources(resources) => Some(resources.clone()),
            _ => None,
        })
        .collect()
}

fn watch_updates(events: &[ProbeEvent]) -> Vec<Vec<PathBuf>> {
    events
        .iter()
        .filter_map(|event| match event {
            ProbeEvent::Watch(folders) => Some(folders.clone()),
            _ => None,
        })
        .collect()
}

#[derive(Clone)]
struct SingleFixture {
    root_a: PathBuf,
    root_b: PathBuf,
    probe: Arc<LoadProbe>,
    _holder: Arc<tempfile::TempDir>,
}

static SINGLE_FIXTURE: Mutex<Option<SingleFixture>> = Mutex::new(None);

struct ClearSingleFixture;

impl Drop for ClearSingleFixture {
    fn drop(&mut self) {
        *SINGLE_FIXTURE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

fn setup_single_fixture() -> (SingleFixture, RestoreServices) {
    let holder = tempfile::tempdir().unwrap();
    let root_a = create_root(holder.path(), "a-project");
    let root_b = create_root(holder.path(), "b-project");
    let original = app_services();
    let probe = Arc::new(LoadProbe::default());
    set_app_services(probe_services(&original, &probe));
    let fixture = SingleFixture {
        root_a,
        root_b,
        probe,
        _holder: Arc::new(holder),
    };
    *SINGLE_FIXTURE.lock().unwrap_or_else(|e| e.into_inner()) = Some(fixture.clone());
    (fixture, RestoreServices(original))
}

#[component]
fn SingleWindowLoadHarness() -> impl IntoElement {
    crate::projects::test_scope();
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    let fixture = SINGLE_FIXTURE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .expect("single-window fixture");
    let root_a_text = fixture.root_a.clone();
    let root_b_text = fixture.root_b.clone();
    let root_a_button = fixture.root_a.clone();
    let root_b_button = fixture.root_b.clone();
    view()
        .size_full()
        .flex_col()
        .child(
            text(move || {
                let screen = current_screen();
                let root = current_project_root();
                let label = if screen == AppScreen::Welcome {
                    "none"
                } else if root == root_a_text {
                    "A"
                } else if root == root_b_text {
                    "B"
                } else {
                    "other"
                };
                format!(
                    "screen={screen:?} root={label} loading={}",
                    crate::store::loading::is_open()
                )
            })
            .test_id("load-status"),
        )
        .child(
            crate::controls::secondary_button("Load A", move || {
                open_project_async(vec![root_a_button.clone()])
            })
            .test_id("load-a"),
        )
        .child(
            crate::controls::secondary_button("Load B", move || {
                open_project_async(vec![root_b_button.clone()])
            })
            .test_id("load-b"),
        )
        .child(
            crate::controls::secondary_button("Back Welcome", back_to_welcome)
                .test_id("load-welcome"),
        )
}

#[test]
fn switching_projects_discards_stale_resource_index_and_watcher_updates() -> Result<(), String> {
    let (fixture, _restore) = setup_single_fixture();
    let _clear = ClearSingleFixture;

    fixture
        .probe
        .block(BlockPoint::IndexResources, &fixture.root_a);
    let mut app = start_single_window()?;
    app.wait_for("id:load-a")?;
    app.press("id:load-a")?;
    pump_until(&mut app, || fixture.probe.entered())?;

    app.press("id:load-b")?;
    app.wait_for("text:screen=Workspace root=B loading=false")?;
    let before_release = fixture.probe.events();
    assert_eq!(
        resource_updates(&before_release),
        vec![vec![resource_name(&fixture.root_b)]]
    );
    assert_eq!(
        watch_updates(&before_release),
        vec![vec![fixture.root_b.clone()]]
    );

    release_gate(&mut app, &fixture.probe)?;
    app.wait_for("text:screen=Workspace root=B loading=false")?;
    let events = fixture.probe.events();
    assert_eq!(
        resource_updates(&events),
        vec![vec![resource_name(&fixture.root_b)]]
    );
    assert_eq!(watch_updates(&events), vec![vec![fixture.root_b.clone()]]);
    assert_eq!(configure_roots(&events).last(), Some(&fixture.root_b));
    assert_eq!(
        product_roots(&events).last(),
        Some(&(fixture.root_b.clone(), "default".to_owned()))
    );
    Ok(())
}

#[test]
fn switching_projects_before_stale_scan_only_applies_new_project_workspace() -> Result<(), String> {
    let (fixture, _restore) = setup_single_fixture();
    let _clear = ClearSingleFixture;

    fixture.probe.block(BlockPoint::ScanFiles, &fixture.root_a);
    let mut app = start_single_window()?;
    app.wait_for("id:load-a")?;
    app.press("id:load-a")?;
    pump_until(&mut app, || fixture.probe.entered())?;

    app.press("id:load-b")?;
    app.wait_for("text:screen=Workspace root=B loading=false")?;
    release_gate(&mut app, &fixture.probe)?;
    app.wait_for("text:screen=Workspace root=B loading=false")?;

    let events = fixture.probe.events();
    assert_eq!(configure_roots(&events), vec![fixture.root_b.clone()]);
    assert_eq!(
        product_roots(&events),
        vec![(fixture.root_b.clone(), "default".to_owned())]
    );
    assert_eq!(
        resource_updates(&events),
        vec![vec![resource_name(&fixture.root_b)]]
    );
    assert_eq!(watch_updates(&events), vec![vec![fixture.root_b.clone()]]);
    Ok(())
}

#[test]
fn returning_to_welcome_ignores_stale_background_load_results() -> Result<(), String> {
    let (fixture, _restore) = setup_single_fixture();
    let _clear = ClearSingleFixture;

    fixture.probe.block(BlockPoint::ScanFiles, &fixture.root_a);
    let mut app = start_single_window()?;
    app.wait_for("id:load-a")?;
    app.press("id:load-a")?;
    pump_until(&mut app, || fixture.probe.entered())?;

    app.press("id:load-welcome")?;
    app.wait_for("text:screen=Welcome root=none loading=false")?;
    let before_release = fixture.probe.events();
    release_gate(&mut app, &fixture.probe)?;
    app.wait_for("text:screen=Welcome root=none loading=false")?;

    let events = fixture.probe.events();
    assert_eq!(
        events, before_release,
        "stale background load must not write back after returning to Welcome"
    );
    assert!(configure_roots(&events).is_empty());
    assert!(product_roots(&events).is_empty());
    assert!(resource_updates(&events).is_empty());
    assert!(watch_updates(&events).is_empty());
    Ok(())
}

#[derive(Clone)]
struct MultiWindowFixture {
    roots: (PathBuf, PathBuf),
    services: (AppServices, AppServices),
    probes: (Arc<LoadProbe>, Arc<LoadProbe>),
    _holder: Arc<tempfile::TempDir>,
}

static MULTI_FIXTURE: Mutex<Option<MultiWindowFixture>> = Mutex::new(None);

struct ClearMultiFixture;

impl Drop for ClearMultiFixture {
    fn drop(&mut self) {
        *MULTI_FIXTURE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

fn setup_multi_fixture() -> (MultiWindowFixture, RestoreServices) {
    let holder = tempfile::tempdir().unwrap();
    let root_a = create_root(holder.path(), "window-a");
    let root_b = create_root(holder.path(), "window-b");
    let original = app_services();
    let probe_a = Arc::new(LoadProbe::default());
    let probe_b = Arc::new(LoadProbe::default());
    let fixture = MultiWindowFixture {
        roots: (root_a, root_b),
        services: (
            probe_services(&original, &probe_a),
            probe_services(&original, &probe_b),
        ),
        probes: (probe_a, probe_b),
        _holder: Arc::new(holder),
    };
    *MULTI_FIXTURE.lock().unwrap_or_else(|e| e.into_inner()) = Some(fixture.clone());
    (fixture, RestoreServices(original))
}

#[component]
fn TwoWindowLoadHarness() -> impl IntoElement {
    let fixture = MULTI_FIXTURE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .expect("multi-window fixture");
    let (root_a, root_b) = fixture.roots;
    let (services_a, services_b) = fixture.services;
    view()
        .child(
            crate::desktop_window()
                .id("load-win-a".to_owned())
                .title(|| "Load Win A".to_owned())
                .default_size(nsh_core::geometry::size(px(520.), px(420.)))
                .content(move || {
                    let root = root_a.clone();
                    let root_label = root.clone();
                    let services = services_a.clone();
                    crate::projects::mount_test_panel(
                        210,
                        "load-win-a",
                        root.clone(),
                        services,
                        crate::Appearance::Light,
                        move || {
                            crate::plugins::initialize();
                            view()
                                .flex_col()
                                .child(
                                    text(move || {
                                        let screen = current_screen();
                                        let label = if screen == AppScreen::Welcome {
                                            "none"
                                        } else if current_project_root() == root_label {
                                            "A"
                                        } else {
                                            "other"
                                        };
                                        format!(
                                            "winA screen={screen:?} root={label} loading={}",
                                            crate::store::loading::is_open()
                                        )
                                    })
                                    .test_id("win-a-status"),
                                )
                                .child(
                                    crate::controls::secondary_button(
                                        "WinA Welcome",
                                        back_to_welcome,
                                    )
                                    .test_id("win-a-welcome"),
                                )
                        },
                    )
                }),
        )
        .child(
            crate::desktop_window()
                .id("load-win-b".to_owned())
                .title(|| "Load Win B".to_owned())
                .default_size(nsh_core::geometry::size(px(520.), px(420.)))
                .content(move || {
                    let root = root_b.clone();
                    let root_label = root.clone();
                    let root_button = root.clone();
                    let services = services_b.clone();
                    crate::projects::mount_test_panel(
                        211,
                        "load-win-b",
                        root.clone(),
                        services,
                        crate::Appearance::Light,
                        move || {
                            crate::plugins::initialize();
                            view()
                                .flex_col()
                                .child(
                                    text(move || {
                                        let label = if current_screen() == AppScreen::Welcome {
                                            "none"
                                        } else if current_project_root() == root_label {
                                            "B"
                                        } else {
                                            "other"
                                        };
                                        format!(
                                            "winB screen={:?} root={label} loading={}",
                                            current_screen(),
                                            crate::store::loading::is_open()
                                        )
                                    })
                                    .test_id("win-b-status"),
                                )
                                .child(
                                    crate::controls::secondary_button("WinB Load", move || {
                                        open_project_async(vec![root_button.clone()])
                                    })
                                    .test_id("win-b-load"),
                                )
                        },
                    )
                }),
        )
}

#[test]
fn canceling_one_window_load_keeps_another_window_task_running() -> Result<(), String> {
    let (fixture, _restore) = setup_multi_fixture();
    let _clear = ClearMultiFixture;

    let (_, root_b) = fixture.roots.clone();
    let (probe_a, probe_b) = fixture.probes.clone();
    probe_b.block(BlockPoint::IndexResources, &root_b);

    let mut config = EngineConfig::new(nsh_engine::Root::of::<TwoWindowLoadHarness>());
    config.environment.os = nsh_core::platform::Os::Linux;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    let mut app = Headless::start(config).map_err(|error| error.to_string())?;

    app.wait_for("id:load-win-b >> id:win-b-load")?;
    app.press("id:load-win-b >> id:win-b-load")?;
    app.wait_for("id:load-win-b >> text:/winB screen=Workspace root=B loading=true/")?;
    pump_until(&mut app, || probe_b.entered())?;

    // Returning window A to Welcome updates only window A's load generation.
    app.press("id:load-win-a >> id:win-a-welcome")?;
    app.wait_for("id:load-win-a >> text:winA screen=Welcome root=none loading=false")?;

    release_gate(&mut app, &probe_b)?;
    app.wait_for("id:load-win-b >> text:winB screen=Workspace root=B loading=false")?;

    let events_b = probe_b.events();
    assert_eq!(
        resource_updates(&events_b),
        vec![vec![resource_name(&root_b)]]
    );
    assert_eq!(watch_updates(&events_b), vec![vec![root_b.clone()]]);
    assert_eq!(configure_roots(&events_b), vec![root_b]);
    assert!(
        configure_roots(&probe_a.events()).is_empty(),
        "window A did not load a project"
    );
    Ok(())
}
