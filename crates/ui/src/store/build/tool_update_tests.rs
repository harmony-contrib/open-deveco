//! Headless tests for the explicit Arkdown update consent flow.
use super::*;
use nsh_engine::{EngineConfig, Points, Root, Size};
use nsh_testing::Headless;
use open_deveco_core::{
    AppServices, BuildArtifact, BuildService, BuildTarget, CoreError, CoreResult, ToolInstallPlan,
    ToolchainSettings,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

static SERIAL: Mutex<()> = Mutex::new(());

struct FakeNpm {
    _dir: tempfile::TempDir,
    root: PathBuf,
    npm: PathBuf,
    recorder: PathBuf,
    release: PathBuf,
    arkdown: PathBuf,
    installs: Arc<AtomicUsize>,
    cancels: Arc<AtomicUsize>,
}

impl FakeNpm {
    fn new(gated: bool) -> Self {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().to_path_buf();
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).expect("bin dir");
        let recorder = root.join("npm-recorder.log");
        let release = root.join("npm-release");
        let arkdown = root.join("arkdown");
        let npm = bin.join("npm");
        let wait = if gated {
            format!(
                "while [ ! -f \"{}\" ]; do sleep 0.02; done\n",
                release.display()
            )
        } else {
            String::new()
        };
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"{}\"\n{wait}echo 'added 1 package in 0.1s'\necho 'installed at {}'\n",
            recorder.display(),
            arkdown.display()
        );
        std::fs::write(&npm, script).expect("fake npm");
        let mut perms = std::fs::metadata(&npm).expect("npm metadata").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&npm, perms).expect("chmod fake npm");

        Self {
            _dir: dir,
            root,
            npm,
            recorder,
            release,
            arkdown,
            installs: Arc::new(AtomicUsize::new(0)),
            cancels: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn tools(&self) -> PathBuf {
        self.root.join("tools")
    }

    fn build(&self, version: Option<&str>) -> Arc<dyn BuildService> {
        let tools = self.tools();
        let args = vec![
            "install".to_owned(),
            "-g".to_owned(),
            "@ohos-rs/arkdown@latest".to_owned(),
            "--prefix".to_owned(),
            tools.display().to_string(),
        ];
        let plan = ToolInstallPlan {
            command: format!("npm {}", args.join(" ")),
            target_dir: tools.clone(),
            args,
            prefix: Some(tools),
        };
        Arc::new(RecordingBuild {
            version: version.map(str::to_owned),
            plan,
            npm: self.npm.clone(),
            arkdown: self.arkdown.clone(),
            installs: self.installs.clone(),
            cancels: self.cancels.clone(),
        })
    }

    fn recorded(&self) -> String {
        std::fs::read_to_string(&self.recorder).unwrap_or_default()
    }
}

struct RecordingBuild {
    version: Option<String>,
    plan: ToolInstallPlan,
    npm: PathBuf,
    arkdown: PathBuf,
    installs: Arc<AtomicUsize>,
    cancels: Arc<AtomicUsize>,
}

impl BuildService for RecordingBuild {
    fn name(&self) -> &'static str {
        "recording-build"
    }
    fn sync_project(&self, _: &Path) -> CoreResult<()> {
        Ok(())
    }
    fn build(&self, _: &Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
        Err(CoreError::NotImplemented("test build"))
    }
    fn arkdown_version(&self, _: &ToolchainSettings) -> CoreResult<Option<String>> {
        Ok(self.version.clone())
    }
    fn arkdown_install_plan(&self, _: &ToolchainSettings) -> ToolInstallPlan {
        self.plan.clone()
    }
    fn install_arkdown(
        &self,
        _: &ToolchainSettings,
        on_log: &mut (dyn FnMut(String) + Send),
    ) -> CoreResult<Option<PathBuf>> {
        self.installs.fetch_add(1, Ordering::SeqCst);
        let output = std::process::Command::new(&self.npm)
            .args(&self.plan.args)
            .output()
            .map_err(|error| CoreError::ProcessFailed(error.to_string()))?;
        if !output.status.success() {
            return Err(CoreError::ProcessFailed(format!(
                "fake npm exited with {}",
                output.status
            )));
        }
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            on_log(line.to_owned());
        }
        Ok(Some(self.arkdown.clone()))
    }
    fn cancel_tool_installs(&self) -> CoreResult<()> {
        if self.installs.load(Ordering::SeqCst) > 0 {
            self.cancels.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

struct RestoreServices(AppServices);
impl Drop for RestoreServices {
    fn drop(&mut self) {
        crate::services::set_app_services(self.0.clone());
    }
}

fn install_build(build: Arc<dyn BuildService>) -> RestoreServices {
    let previous = crate::services::default_services();
    let mut services = crate::services::test_services();
    services.build = build;
    crate::services::set_app_services(services);
    RestoreServices(previous)
}

#[derive(Clone, Default)]
struct HarnessReady(bool);

#[component]
fn StartupConsentHarness() -> impl IntoElement {
    crate::projects::test_scope();
    crate::projects::test_focus_scope();
    if !global::<HarnessReady>().with_untracked(|ready| ready.0) {
        global::<HarnessReady>().update(|ready| ready.0 = true);
        crate::initialize_ui();
    }
    view()
        .size_full()
        .flex_col()
        .child(crate::root_content())
        .child(text(|| {
            format!("probe-status={}", crate::store::status_message())
        }))
        .child(text(|| {
            format!("probe-detail={}", crate::store::arkdown_install_detail())
        }))
        .child(text(|| {
            format!("probe-installing={}", crate::store::arkdown_installing())
        }))
}

fn start_harness() -> Result<Headless, String> {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<StartupConsentHarness>());
    config.environment.os = nsh_core::platform::Os::MacOs;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    config.viewport = Size::new(Points(1100.0), Points(760.0));
    Headless::start(config).map_err(|error| error.to_string())
}

fn wait_until(app: &mut Headless, mut done: impl FnMut(&Headless) -> bool) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(app) {
        if Instant::now() >= deadline {
            return Err("condition not reached before timeout".into());
        }
        app.wait(Duration::from_millis(20))?;
    }
    Ok(())
}

fn rendered_text(app: &Headless) -> String {
    app.screen().texts().join("\n")
}

fn assert_versioned(text: &str, current: &str, required: &str) {
    assert!(
        text.contains(current),
        "missing current version in {text:?}"
    );
    assert!(
        text.contains(required),
        "missing required version in {text:?}"
    );
    assert!(
        !text.contains("%{"),
        "unsubstituted placeholder in {text:?}"
    );
    assert!(!text.contains("{current}"), "raw placeholder in {text:?}");
    assert!(!text.contains("{min}"), "raw placeholder in {text:?}");
}

#[test]
fn startup_prompt_shows_details_and_does_not_spawn_npm_before_consent() -> Result<(), String> {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let fixture = FakeNpm::new(false);
    let _restore = install_build(fixture.build(Some("0.1.9")));
    let mut app = start_harness()?;
    app.wait_for("id:arkdown-update-prompt")?;
    assert_eq!(fixture.installs.load(Ordering::SeqCst), 0);
    assert!(
        !fixture.recorder.exists(),
        "npm must not run before consent"
    );
    let text = rendered_text(&app);
    assert_versioned(&text, "0.1.9", "0.1.10");
    let tools = fixture.tools().display().to_string();
    assert!(text.contains(&format!(
        "npm install -g @ohos-rs/arkdown@latest --prefix {tools}"
    )));
    assert!(text.contains(&tools), "missing target directory {tools}");
    assert!(app.screen().layout("id:arkdown-update-confirm")?.is_some());
    assert!(app.screen().layout("id:arkdown-update-defer")?.is_some());
    assert!(app.screen().layout("id:arkdown-update-cancel")?.is_some());
    Ok(())
}

#[test]
fn cancel_and_defer_close_the_prompt_without_spawning_npm() -> Result<(), String> {
    for action in ["cancel", "defer"] {
        let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
        let fixture = FakeNpm::new(false);
        let _restore = install_build(fixture.build(Some("0.1.9")));
        let mut app = start_harness()?;
        app.wait_for("id:arkdown-update-prompt")?;
        app.press(&format!("id:arkdown-update-{action}"))?;
        app.wait_for_gone("id:arkdown-update-prompt", Duration::from_secs(2))?;
        app.wait(Duration::from_millis(150))?;
        assert_eq!(fixture.installs.load(Ordering::SeqCst), 0);
        assert!(!fixture.recorder.exists(), "{action} must not spawn npm");
        let text = rendered_text(&app);
        let status = text
            .lines()
            .find(|line| line.starts_with("probe-status="))
            .unwrap_or("");
        assert_versioned(status, "0.1.9", "0.1.10");
    }
    Ok(())
}

#[test]
fn explicit_update_spawns_fake_npm_and_keeps_versioned_status_logs() -> Result<(), String> {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let fixture = FakeNpm::new(true);
    let _restore = install_build(fixture.build(Some("0.1.9")));
    let mut app = start_harness()?;
    app.wait_for("id:arkdown-update-prompt")?;
    app.press("id:arkdown-update-confirm")?;
    wait_until(&mut app, |_| fixture.recorder.exists())?;
    app.wait_for_gone("id:arkdown-update-prompt", Duration::from_secs(2))?;
    assert_eq!(fixture.installs.load(Ordering::SeqCst), 1);
    let expected: Vec<String> = vec![
        "install".into(),
        "-g".into(),
        "@ohos-rs/arkdown@latest".into(),
        "--prefix".into(),
        fixture.tools().display().to_string(),
    ];
    let recorded: Vec<String> = fixture
        .recorded()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    assert_eq!(recorded, expected);
    app.wait_for("probe-installing=true")?;
    let text = rendered_text(&app);
    let status = text
        .lines()
        .find(|line| line.starts_with("probe-status="))
        .unwrap_or("");
    let detail = text
        .lines()
        .find(|line| line.starts_with("probe-detail="))
        .unwrap_or("");
    assert_versioned(status, "0.1.9", "0.1.10");
    assert_versioned(detail, "0.1.9", "0.1.10");
    std::fs::write(&fixture.release, "release").map_err(|error| error.to_string())?;
    wait_until(&mut app, |app| {
        rendered_text(app).contains("probe-installing=false")
    })?;
    assert_eq!(fixture.installs.load(Ordering::SeqCst), 1);
    Ok(())
}

#[test]
fn exit_hook_only_cancels_active_install_and_never_starts_npm() -> Result<(), String> {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let fixture = FakeNpm::new(true);
    let _restore = install_build(fixture.build(Some("0.1.9")));
    let mut app = start_harness()?;
    app.wait_for("id:arkdown-update-prompt")?;
    crate::store::shutdown_tool_installs();
    assert_eq!(fixture.cancels.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.installs.load(Ordering::SeqCst), 0);
    assert!(
        !fixture.recorder.exists(),
        "exit hook must not start npm while only the consent prompt is open"
    );

    app.press("id:arkdown-update-confirm")?;
    wait_until(&mut app, |_| fixture.recorder.exists())?;
    app.wait_for("probe-installing=true")?;
    crate::store::shutdown_tool_installs();
    assert_eq!(fixture.cancels.load(Ordering::SeqCst), 1);
    std::fs::write(&fixture.release, "release").map_err(|error| error.to_string())?;
    wait_until(&mut app, |app| {
        rendered_text(app).contains("probe-installing=false")
    })?;
    Ok(())
}

#[test]
fn trust_confirmation_does_not_consent_to_global_arkdown_update() -> Result<(), String> {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let fixture = FakeNpm::new(false);
    let _restore = install_build(fixture.build(Some("0.1.9")));
    let project = fixture.root.join("untrusted-project");
    std::fs::create_dir_all(&project).map_err(|error| error.to_string())?;
    crate::projects::set_desktop_requests(vec![(project, 0)], || None);
    let mut config = EngineConfig::new(Root::of::<crate::App>());
    config.environment.os = nsh_core::platform::Os::MacOs;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    config.viewport = Size::new(Points(1160.0), Points(740.0));
    let mut app = Headless::start(config).map_err(|error| error.to_string())?;
    app.wait_for("id:trust-prompt")?;
    app.wait_for("id:arkdown-update-prompt")?;
    assert_eq!(fixture.installs.load(Ordering::SeqCst), 0);
    assert!(!fixture.recorder.exists());
    app.press("id:trust-project")?;
    app.wait_for_gone("id:trust-prompt", Duration::from_secs(2))?;
    app.wait(Duration::from_millis(150))?;
    assert_eq!(fixture.installs.load(Ordering::SeqCst), 0);
    assert!(
        !fixture.recorder.exists(),
        "trusting the project must not spawn npm"
    );
    app.wait_for("id:arkdown-update-prompt")?;
    app.press("id:arkdown-update-cancel")?;
    app.wait_for_gone("id:arkdown-update-prompt", Duration::from_secs(2))?;
    assert_eq!(fixture.installs.load(Ordering::SeqCst), 0);
    assert!(!fixture.recorder.exists());
    crate::projects::set_desktop_requests(vec![], || None);
    Ok(())
}
