use super::*;
use open_deveco_core::{LogRecordLevel, ProjectService, ProjectTreeItem};

#[derive(Default)]
struct Project {
    pause: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
    created: Mutex<Vec<Scaffold>>,
}

impl CloudProject for Project {
    fn inventory(&self, _: &Path) -> CoreResult<Inventory> {
        if let Some((entered, resume)) = self.pause.lock().unwrap().take() {
            entered.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        Ok(Inventory::default())
    }
    fn create(&self, _: &Path, request: &Scaffold) -> CoreResult<Vec<PathBuf>> {
        if request.name == "taken" {
            return Err(CoreError::InvalidInput("Name in use".into()));
        }
        self.created.lock().unwrap().push(request.clone());
        Ok(vec![
            "workspace/CloudProgram/cloudfunctions/example/index.js".into(),
        ])
    }
}

impl ProjectService for Project {
    fn cloud_project(&self) -> Option<&dyn CloudProject> {
        Some(self)
    }
    fn name(&self) -> &'static str {
        "cloud-drafts"
    }
    fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
        Ok(ProjectInfo {
            arkui_x: None,
            name: "open-deveco".into(),
            root: root.to_path_buf(),
            bundle_name: Some("com.opendeveco.sample".into()),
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
    fn index_resources(&self, _: &Path) -> CoreResult<Vec<ResourceEntry>> {
        Ok(Vec::new())
    }
    fn extract_outline(&self, _: &Path, _: &str) -> CoreResult<Vec<OutlineSymbol>> {
        Ok(Vec::new())
    }
    fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        Ok(ToolchainSettings::default())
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

#[component]
fn Explorer() -> impl IntoElement {
    init_i18n(LanguageOption::En);
    crate::theme::apply_ide_theme();
    crate::plugins::initialize();
    store::seed_plugin_editor();
    state().update(|s| {
        s.project.root = "workspace".into();
        s.cloud.loaded = true;
    });
    let _timer = set_interval(Duration::from_millis(20), poll);
    view()
        .size_full()
        .flex_col()
        .child(panel::sidebar())
        .child(text(|| if busy() { "Scanning" } else { "Idle" }))
}

fn start_refresh() -> Result<(Restore, Arc<Project>, Headless, mpsc::Sender<()>), String> {
    let original = app_services();
    let restore = Restore(original.clone());
    let project = Arc::new(Project::default());
    set_app_services(AppServices {
        project: project.clone(),
        ..original
    });
    let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Explorer>());
    cfg.environment.os = nsh_core::platform::Os::MacOs;
    cfg.viewport = nsh_engine::Size::new(px(900.), px(740.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:cloud.new")?;
    let (entered, waiting) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    *project.pause.lock().unwrap() = Some((entered, resume));
    ui.press("id:cloud.refresh-files")?;
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    Ok((restore, project, ui, release))
}

#[test]
fn a_function_draft_survives_inventory_refresh_and_submits_once() -> Result<(), String> {
    let (_restore, project, mut ui, release) = start_refresh()?;
    ui.press("id:cloud.new")?;
    ui.press("Cloud Function")?;
    ui.wait_for("New Cloud Function")?;
    assert_eq!(ui.screen().count("id:cloud.json")?, 0);
    ui.type_text("id:cloud.name", "example")?;
    ui.press_key("enter")?;
    assert!(!ui.screen().enabled("id:cloud.create")?);
    assert!(ui.screen().enabled("id:cloud.dismiss")?);
    assert!(project.created.lock().unwrap().is_empty());
    release.send(()).unwrap();
    ui.wait_for("Idle")?;
    assert_eq!(ui.screen().input_text("id:cloud.name")?, Some("example"));
    assert!(ui.screen().enabled("id:cloud.create")?);
    ui.press_key("enter")?;
    ui.wait_for_gone("id:cloud.draft", Duration::from_secs(2))?;
    let created = project.created.lock().unwrap();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].name, "example");
    assert_eq!(created[0].kind, Kind::Function);
    Ok(())
}

#[test]
fn dismissing_an_object_draft_does_not_stop_refresh_or_write_files() -> Result<(), String> {
    let (_restore, project, mut ui, release) = start_refresh()?;
    ui.press("id:cloud.new")?;
    ui.press("Cloud DB Object Type")?;
    ui.wait_for("New Cloud DB Object Type")?;
    ui.wait_for("id:cloud.json")?;
    ui.type_text("id:cloud.name", "Book")?;
    ui.press_key("escape")?;
    ui.wait_for_gone("id:cloud.draft", Duration::from_secs(2))?;
    ui.wait_for("Scanning")?;
    release.send(()).unwrap();
    ui.wait_for("Idle")?;
    ui.press("id:cloud.new")?;
    ui.press("Cloud Function")?;
    ui.wait_for("id:cloud.name")?;
    assert_eq!(ui.screen().input_text("id:cloud.name")?, Some(""));
    assert!(!ui.screen().enabled("id:cloud.create")?);
    ui.press("id:cloud.dismiss")?;
    ui.wait_for_gone("id:cloud.draft", Duration::from_secs(2))?;
    assert!(project.created.lock().unwrap().is_empty());
    Ok(())
}

#[test]
fn a_rejected_name_stays_editable_in_the_dialog() -> Result<(), String> {
    let (_restore, project, mut ui, release) = start_refresh()?;
    release.send(()).unwrap();
    ui.wait_for("Idle")?;
    ui.press("id:cloud.new")?;
    ui.press("Cloud Function")?;
    ui.wait_for("id:cloud.name")?;
    ui.type_text("id:cloud.name", "taken")?;
    ui.press("id:cloud.create")?;
    ui.wait_for("invalid input: Name in use")?;
    assert_eq!(ui.screen().input_text("id:cloud.name")?, Some("taken"));
    assert!(ui.screen().enabled("id:cloud.create")?);
    ui.press("id:cloud.dismiss")?;
    ui.wait_for_gone("id:cloud.draft", Duration::from_secs(2))?;
    assert!(project.created.lock().unwrap().is_empty());
    Ok(())
}
