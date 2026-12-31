use super::*;
use crate::services::set_app_services;
use nsh_core::{
    EventKind, EventPayload,
    platform::{ColorScheme, Os},
};
use nsh_engine::{EngineConfig, Size};
use nsh_testing::{Headless, TouchAction, TouchPointer};
use open_deveco_core::{
    AppServices, CoreError, CoreResult, OutlineSymbol, PreviewService, ProjectInfo, ProjectService,
    ProjectTreeItem, RecentProjectRecord, ResourceEntry, ToolchainSettings,
};
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

fn setup() {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
    store::seed_plugin_editor();
}

#[component]
fn Controls() -> impl IntoElement {
    setup();
    let panel = Panel::new();
    let room = signal(238.);
    panel.custom.set(vec![PreviewPreset {
        id: "Lab phone".into(),
        profile: PreviewDeviceProfile::default(),
        corner_radius: Some(8),
    }]);
    view()
        .size_full()
        .flex_col()
        .child(titlebar(panel))
        .child(actions(panel, room))
        .child(when(
            move || panel.manager.get(),
            move || profiles::manager(panel, room),
        ))
        .child(view().flex_1())
        .child(
            view()
                .test_id("outside")
                .h(px(30.))
                .w_full()
                .on_press(|| {}),
        )
}

fn start_controls() -> Headless {
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Controls>());
    cfg.environment.os = Os::MacOs;
    cfg.viewport = Size::new(px(238.), px(850.));
    Headless::start(cfg).unwrap()
}

#[test]
fn preview_actions_follow_input_and_live_state() -> Result<(), String> {
    let mut ui = start_controls();
    ui.wait_for("id:preview.devices")?;
    for id in [
        "id:preview.play",
        "id:preview.refresh",
        "id:debugger.preview",
    ] {
        assert!(!ui.screen().enabled(id)?);
    }
    assert!(ui.screen().selected("id:preview.live")?);
    ui.press("id:preview.live")?;
    assert!(!ui.screen().selected("id:preview.live")?);
    ui.press("Options")?;
    ui.wait_for("id:preview.mocks")?;
    assert!(!ui.screen().enabled("id:preview.mocks")?);
    Ok(())
}

#[test]
fn profile_escape_respects_child_menus_and_outside_press_dismisses() -> Result<(), String> {
    let mut ui = start_controls();
    ui.wait_for("id:preview.devices")?;
    ui.press("id:preview.devices")?;
    ui.wait_for("id:profiles.new")?;
    ui.press("id:profiles.new")?;
    ui.wait_for("id:profiles.name")?;
    ui.type_text("id:profiles.name", "Small")?;
    ui.press("Phone")?;
    ui.wait_for("Foldable")?;
    ui.press_key("escape")?;
    ui.wait_for_gone("Foldable", Duration::from_secs(1))?;
    assert_eq!(ui.screen().input_text("id:profiles.name")?, Some("Small"));
    for id in ["id:profiles.manager", "id:profiles.name", "Phone", "OK"] {
        let layout = ui.screen().layout(id)?.unwrap();
        assert!(
            !layout.clipped && layout.bounds.right() <= px(238.),
            "{id}: {layout:?}"
        );
    }
    ui.press_key("escape")?;
    ui.wait_for("id:profiles.delete")?;
    ui.press("id:profiles.delete")?;
    ui.wait_for("id:profiles.confirm-delete")?;
    ui.press("id:profiles.cancel-delete")?;
    ui.wait_for("Lab phone")?;
    ui.press("id:outside")?;
    ui.wait_for_gone("id:profiles.manager", Duration::from_secs(1))
}

#[component]
fn Structural() -> impl IntoElement {
    setup();
    let panel = Panel::new();
    panel.snapshot.set(Some(PreviewSnapshot {
        nodes: [
            "ListItem",
            "GridItem",
            "TextInput",
            "TextArea",
            "Checkbox",
            "Radio",
        ]
        .into_iter()
        .map(|kind| PreviewNode {
            kind: kind.into(),
            ..Default::default()
        })
        .collect(),
        ..Default::default()
    }));
    outline(panel)
}

#[test]
fn structural_controls_follow_live_theme_changes() -> Result<(), String> {
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Structural>());
    cfg.environment.color_scheme = ColorScheme::Light;
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:preview.node-TextInput")?;
    for (scheme, expected) in [
        (ColorScheme::Light, 0xe1e8f1ff),
        (ColorScheme::Dark, 0x384454ff),
    ] {
        ui.set_environment("appearance", |env| env.color_scheme = scheme)?;
        for kind in ["ListItem", "GridItem", "TextInput", "TextArea"] {
            let style = ui
                .screen()
                .view_style(&format!("id:preview.node-{kind}"))?
                .unwrap();
            assert_eq!(style.background_color, Some(expected), "{kind}");
        }
    }
    Ok(())
}

#[derive(Default)]
struct Recorder(Mutex<Vec<PreviewInputEvent>>);
impl PreviewService for Recorder {
    fn name(&self) -> &'static str {
        "canvas"
    }
    fn state(&self) -> PreviewState {
        PreviewState::Stopped
    }
    fn start_preview(&self, _: &Path) -> CoreResult<()> {
        unreachable!()
    }
    fn stop_preview(&self) -> CoreResult<()> {
        Ok(())
    }
    fn send_input(&self, event: PreviewInputEvent) -> CoreResult<()> {
        self.0.lock().unwrap().push(event);
        Ok(())
    }
}
struct Restore(AppServices);
impl Drop for Restore {
    fn drop(&mut self) {
        set_app_services(self.0.clone());
    }
}
#[component]
fn Canvas() -> impl IntoElement {
    setup();
    let panel = Panel::new();
    view()
        .size_full()
        .flex_col()
        .child(text_field().test_id("blur-target"))
        .child(canvas_view(
            panel,
            || 200.,
            element_ref(),
            element_ref(),
            signal((0., 0.)),
        ))
}

#[test]
fn held_space_pans_without_typing_and_blur_releases_the_canvas() -> Result<(), String> {
    let mut services = app_services();
    let _restore = Restore(services.clone());
    let recorder = Arc::new(Recorder::default());
    services.preview = recorder.clone();
    set_app_services(services);
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Canvas>());
    cfg.environment.os = Os::Linux;
    let mut ui = Headless::start(cfg).unwrap();
    let target = "id:preview.canvas-0";
    ui.wait_for(target)?;
    let tap = || {
        TouchPointer::new(
            1,
            vec![
                TouchAction::Down {
                    target: target.into(),
                    position: None,
                },
                TouchAction::Up,
            ],
        )
    };
    ui.touch(&[tap()])?;
    ui.press_key("a")?;
    let mut space = KeyEvent::default();
    space.key = " ".into();
    ui.engine().control().dispatch_event(
        ui.screen().id(target)?,
        EventKind::KeyDown,
        EventPayload::Key(space),
    );
    ui.touch(&[tap()])?;
    ui.type_text("id:blur-target", "x")?;
    ui.touch(&[tap()])?;
    let events = recorder.0.lock().unwrap();
    assert!(
        matches!(events.as_slice(),[
        PreviewInputEvent::Press(..),PreviewInputEvent::Release(..),
        PreviewInputEvent::Text(letter),PreviewInputEvent::Press(..),
        PreviewInputEvent::Release(..)
    ] if letter == "a"),
        "{events:?}"
    );
    Ok(())
}

#[component]
fn Devices() -> impl IntoElement {
    setup();
    let panel = Panel::new();
    panel.snapshot.set(Some(PreviewSnapshot {
        rich_previewer_path: Some("mock".into()),
        ..Default::default()
    }));
    panel.multi.set(true);
    panel.count.set(3);
    for view in panel.views.iter().take(3) {
        view.name
            .set(Some("Long profile name with limited space".into()));
        view.screen.set((500, 960));
        view.frame.set(Some(ImageSrc::rgba(1, 1, [255; 4])));
    }
    panel_body(panel)
}

#[test]
fn narrow_multi_device_grid_keeps_controls_and_settings_reachable() -> Result<(), String> {
    let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Devices>());
    cfg.viewport = Size::new(px(236.), px(480.));
    let mut ui = Headless::start(cfg).unwrap();
    ui.wait_for("id:preview.grid")?;
    let settings = "id:preview.device-settings-2";
    ui.scroll("id:preview.grid", px(500.))?;
    let button = ui.screen().layout(settings)?.unwrap();
    assert!(
        !button.clipped && button.bounds.right() <= px(236.),
        "{button:?}"
    );
    ui.press(settings)?;
    ui.wait_for("id:preview.settings-close")?;
    let close = ui.screen().layout("id:preview.settings-close")?.unwrap();
    assert!(
        !close.clipped && close.bounds.right() <= px(236.),
        "{close:?}"
    );
    ui.press("id:preview.settings-close")?;
    ui.wait_for_gone("id:preview.settings", Duration::from_secs(1))
}

struct PreviewProject {
    inner: Arc<dyn ProjectService>,
    presets: Mutex<Vec<PreviewPreset>>,
    persist: AtomicBool,
    saves: AtomicUsize,
}

impl PreviewProject {
    fn new() -> Self {
        Self {
            inner: crate::services::test_services().project,
            presets: Mutex::new(Vec::new()),
            persist: AtomicBool::new(false),
            saves: AtomicUsize::new(0),
        }
    }
    fn allow_persistence(&self, allow: bool) {
        self.persist.store(allow, Ordering::SeqCst);
    }
    fn saved(&self) -> Vec<PreviewPreset> {
        self.presets.lock().unwrap().clone()
    }
    fn saves(&self) -> usize {
        self.saves.load(Ordering::SeqCst)
    }
}

impl ProjectService for PreviewProject {
    fn name(&self) -> &'static str {
        "preview-test-project"
    }
    fn detect_project(&self, root: &Path) -> CoreResult<ProjectInfo> {
        self.inner.detect_project(root)
    }
    fn list_recent_projects(&self) -> CoreResult<Vec<RecentProjectRecord>> {
        self.inner.list_recent_projects()
    }
    fn save_recent_project(&self, project: &ProjectInfo) -> CoreResult<()> {
        self.inner.save_recent_project(project)
    }
    fn list_project_files(&self, root: &Path) -> CoreResult<Vec<ProjectTreeItem>> {
        self.inner.list_project_files(root)
    }
    fn read_project_file(&self, file_path: &Path) -> CoreResult<String> {
        self.inner.read_project_file(file_path)
    }
    fn write_project_file(&self, file_path: &Path, content: &str) -> CoreResult<()> {
        self.inner.write_project_file(file_path, content)
    }
    fn rename_project_file(&self, old_path: &Path, new_path: &Path) -> CoreResult<()> {
        self.inner.rename_project_file(old_path, new_path)
    }
    fn create_project_entry(
        &self,
        workspace_root: &Path,
        relative_path: &Path,
        is_dir: bool,
    ) -> CoreResult<()> {
        self.inner
            .create_project_entry(workspace_root, relative_path, is_dir)
    }
    fn delete_project_entry(&self, workspace_root: &Path, relative_path: &Path) -> CoreResult<()> {
        self.inner
            .delete_project_entry(workspace_root, relative_path)
    }
    fn index_resources(&self, workspace_root: &Path) -> CoreResult<Vec<ResourceEntry>> {
        self.inner.index_resources(workspace_root)
    }
    fn extract_outline(&self, file_path: &Path, content: &str) -> CoreResult<Vec<OutlineSymbol>> {
        self.inner.extract_outline(file_path, content)
    }
    fn load_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        self.inner.load_toolchain_settings()
    }
    fn save_toolchain_settings(&self, settings: &ToolchainSettings) -> CoreResult<()> {
        self.inner.save_toolchain_settings(settings)
    }
    fn load_ui_locale(&self) -> CoreResult<Option<String>> {
        self.inner.load_ui_locale()
    }
    fn save_ui_locale(&self, locale: Option<&str>) -> CoreResult<()> {
        self.inner.save_ui_locale(locale)
    }
    fn load_log_level(&self) -> CoreResult<Option<String>> {
        self.inner.load_log_level()
    }
    fn save_log_level(&self, level: open_deveco_core::LogRecordLevel) -> CoreResult<()> {
        self.inner.save_log_level(level)
    }
    fn detect_toolchain_settings(&self) -> CoreResult<ToolchainSettings> {
        self.inner.detect_toolchain_settings()
    }
    fn watch_workspace(&self, workspace_root: &Path) -> CoreResult<()> {
        self.inner.watch_workspace(workspace_root)
    }
    fn take_workspace_changed(&self) -> bool {
        self.inner.take_workspace_changed()
    }
    fn resolve_resource(
        &self,
        workspace_root: &Path,
        resource_expr: &str,
    ) -> CoreResult<Option<String>> {
        self.inner.resolve_resource(workspace_root, resource_expr)
    }
    fn preview_presets(&self, _root: &Path) -> CoreResult<Vec<PreviewPreset>> {
        Ok(self.saved())
    }
    fn save_preview_presets(&self, _root: &Path, presets: &[PreviewPreset]) -> CoreResult<()> {
        self.saves.fetch_add(1, Ordering::SeqCst);
        if !self.persist.load(Ordering::SeqCst) {
            return Err(CoreError::NotImplemented("preview profiles"));
        }
        *self.presets.lock().unwrap() = presets.to_vec();
        Ok(())
    }
}

fn install_preview_project(project: Arc<PreviewProject>) -> Restore {
    let original = app_services();
    let mut services = crate::services::test_services();
    services.project = project;
    set_app_services(services);
    Restore(original)
}

fn open_new_profile(ui: &mut Headless) -> Result<(), String> {
    ui.wait_for("id:preview.devices")?;
    ui.press("id:preview.devices")?;
    ui.wait_for("id:profiles.new")?;
    ui.press("id:profiles.new")?;
    ui.wait_for("id:profiles.name")
}

#[test]
fn profile_form_revalidates_edits_and_shows_save_failure_in_place() -> Result<(), String> {
    let project = Arc::new(PreviewProject::new());
    let _restore = install_preview_project(project.clone());
    let mut ui = start_controls();
    open_new_profile(&mut ui)?;

    // Empty ID: submitting shows validation and keeps the form open.
    ui.press("id:profiles.ok")?;
    ui.wait_for("id:profiles.error")?;
    let invalid = "Enter a unique ID, 20–3000 px per side, 120–640 DPI and a radius up to half the shorter side.";
    assert!(ui.screen().shows(invalid), "{:?}", ui.screen().texts());
    assert_eq!(ui.screen().input_text("id:profiles.name")?, Some(""));

    // Correcting the ID updates validation immediately and clears the stale error.
    ui.type_text("id:profiles.name", "Lab")?;
    ui.wait_for_gone("id:profiles.error", Duration::from_secs(1))?;
    assert_eq!(ui.screen().input_text("id:profiles.name")?, Some("Lab"));
    assert_eq!(project.saves(), 0);

    // Switching the device type updates the draft fields in the open form.
    ui.press("Phone")?;
    ui.wait_for("Tablet")?;
    ui.press("Tablet")?;
    ui.wait_until("Tablet dimensions", Duration::from_secs(1), |screen| {
        screen.input_text("id:profiles.width").ok().flatten() == Some("2560")
            && screen.input_text("id:profiles.height").ok().flatten() == Some("1600")
            && screen.input_text("id:profiles.dpi").ok().flatten() == Some("400")
    })?;
    assert!(!ui.screen().matches("id:profiles.error")?);

    // A non-persistable service fails the save: the draft stays open with the reason.
    ui.press("id:profiles.ok")?;
    let reason = "feature not implemented: preview profiles";
    ui.wait_until("save failure shown", Duration::from_secs(1), |screen| {
        screen.matches("id:profiles.error") == Ok(true) && screen.shows(reason)
    })?;
    assert_eq!(project.saves(), 1);
    assert!(project.saved().is_empty());
    assert_eq!(ui.screen().input_text("id:profiles.name")?, Some("Lab"));
    assert_eq!(ui.screen().input_text("id:profiles.width")?, Some("2560"));
    assert_eq!(ui.screen().input_text("id:profiles.height")?, Some("1600"));
    assert_eq!(ui.screen().input_text("id:profiles.dpi")?, Some("400"));
    assert!(ui.screen().matches("id:profiles.manager")?);
    Ok(())
}

#[test]
fn profile_form_retains_draft_after_save_failure_and_succeeds_on_retry() -> Result<(), String> {
    let project = Arc::new(PreviewProject::new());
    let _restore = install_preview_project(project.clone());
    let mut ui = start_controls();
    open_new_profile(&mut ui)?;

    ui.type_text("id:profiles.name", "Lab")?;
    ui.press("Phone")?;
    ui.wait_for("Tablet")?;
    ui.press("Tablet")?;
    ui.wait_until("Tablet dimensions", Duration::from_secs(1), |screen| {
        screen.input_text("id:profiles.width").ok().flatten() == Some("2560")
    })?;

    ui.press("id:profiles.ok")?;
    let reason = "feature not implemented: preview profiles";
    ui.wait_until("save failure shown", Duration::from_secs(1), |screen| {
        screen.matches("id:profiles.error") == Ok(true) && screen.shows(reason)
    })?;
    assert_eq!(project.saves(), 1);
    assert_eq!(ui.screen().input_text("id:profiles.name")?, Some("Lab"));

    // Retrying after persistence becomes available saves the retained draft and closes.
    project.allow_persistence(true);
    ui.press("id:profiles.ok")?;
    ui.wait_for_gone("id:profiles.name", Duration::from_secs(1))?;
    assert_eq!(project.saves(), 2);
    let saved = project.saved();
    let profile = saved
        .iter()
        .find(|preset| preset.id == "Lab")
        .expect("saved profile");
    assert_eq!(
        profile.profile.device,
        open_deveco_core::PreviewDevice::Tablet
    );
    assert_eq!(profile.profile.width, 2560);
    assert_eq!(profile.profile.height, 1600);
    assert_eq!(profile.profile.dpi, 400);

    // The saved profile is listed and can be reopened without stale errors.
    ui.wait_for("Lab")?;
    let row = ui.screen().layout("id:profiles.manager")?.unwrap();
    assert!(!row.clipped);
    Ok(())
}
