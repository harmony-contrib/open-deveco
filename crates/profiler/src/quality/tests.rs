use super::*;
use open_deveco_core::{
    DeviceInfo, LaunchConfig, QualityFormat, QualityOutcome, QualityRule::*, QualitySettings,
    UiInspectorNode, UiRect,
};
use std::{path::Path, sync::atomic::AtomicUsize};

pub(super) fn sample() -> UiInspectorSnapshot {
    let node = UiInspectorNode {
        widget_type: "Button".into(),
        clickable: true,
        visible: true,
        text: "private input".into(),
        rect: UiRect::parse("[0,0][95,96]"),
        attributes: vec![
            ("bundleName".into(), "org.demo".into()),
            ("fontColor".into(), "#999".into()),
            ("backgroundColor".into(), "#aaa".into()),
            ("source".into(), "../outside.ets:3:1".into()),
        ],
        ..Default::default()
    };
    let mut second = node.clone();
    second.rect = UiRect::parse("[40,30][136,130]");
    second
        .attributes
        .push(("accessibilityText".into(), "save".into()));
    let mut system = node.clone();
    system.attributes[0].1 = "org.system".into();
    UiInspectorSnapshot {
        nodes: vec![node, second, system],
        screen_width: 128,
        screen_height: 128,
        screenshot_png: Some(vec![71, 39, 83]),
        ..Default::default()
    }
}

fn request() -> AppQualityRequest {
    AppQualityRequest {
        launch: LaunchConfig {
            device_id: "demo-device".into(),
            bundle_name: "org.demo".into(),
            ability_name: "Main".into(),
            ..Default::default()
        },
        settings: QualitySettings {
            categories: vec![Ux, Stability],
            swipes: 1,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[derive(Default)]
struct Mock {
    faults: AtomicUsize,
    swipes: AtomicUsize,
    restarts: AtomicUsize,
    lose_focus: AtomicBool,
    alive: AtomicBool,
    captured_tree: AtomicBool,
    screenshots: AtomicUsize,
}
impl DeviceService for Mock {
    fn name(&self) -> &'static str {
        "test"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        Ok(vec![])
    }
    fn install_package(&self, _: &str, _: &Path) -> CoreResult<()> {
        panic!("no deployment")
    }
    fn foreground_bundle(&self, _: &str) -> CoreResult<String> {
        Ok(if self.alive.load(Ordering::Relaxed) {
            "org.demo"
        } else {
            "org.other"
        }
        .into())
    }
    fn launch_ability(&self, _: &LaunchConfig) -> CoreResult<String> {
        self.restarts.fetch_add(1, Ordering::Relaxed);
        self.alive.store(true, Ordering::Relaxed);
        Ok(String::new())
    }
    fn force_stop_bundle(&self, id: &str, bundle: &str) -> CoreResult<()> {
        assert_eq!((id, bundle), ("demo-device", "org.demo"));
        Ok(())
    }
    fn resolve_pid(&self, _: &str, _: &str) -> CoreResult<Option<u32>> {
        Ok(Some(7))
    }
    fn sample_energy(
        &self,
        target: &ProfileTarget,
        _: &AtomicBool,
    ) -> CoreResult<open_deveco_core::energy::EnergyReading> {
        assert_eq!(target.kind, ProfileSampleKind::Energy);
        assert_eq!(target.pid, Some(7));
        Ok(open_deveco_core::energy::EnergyReading {
            background_lock_ms: Some(31_000),
            timer_interval_ms: Some(500),
            location_interval_ms: Some(2000),
            background: Some(true),
            ..Default::default()
        })
    }
    fn display_density(&self, _: &str) -> CoreResult<f64> {
        Ok(2.)
    }
    fn render_tree(&self, _: &str) -> CoreResult<String> {
        self.captured_tree.store(true, Ordering::Release);
        Ok(String::new())
    }
    fn capture_ui_inspector(&self, _: &str) -> CoreResult<UiInspectorSnapshot> {
        self.screenshots.fetch_add(1, Ordering::Relaxed);
        if self.lose_focus.load(Ordering::Relaxed) {
            self.alive.store(false, Ordering::Relaxed)
        }
        Ok(sample())
    }
    fn send_device_input(&self, _: &str, input: DeviceInput) -> CoreResult<()> {
        assert!(matches!(input, DeviceInput::Swipe { .. }));
        self.swipes.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    fn fault_names(&self, _: &str) -> CoreResult<Vec<String>> {
        let mut names = vec!["appfreeze-org.demo-123-1".into()];
        if self.faults.fetch_add(1, Ordering::Relaxed) != 0 {
            names.extend([
                "jscrash-org.demo-23-2".into(),
                "cppcrash-org.demo.other-23-2".into(),
            ])
        }
        Ok(names)
    }
}

#[test]
fn automatic_run_filters_windows_and_faults_and_exports_without_private_input() {
    let device = Mock::default();
    let mut report = analyze(Some(&device), &request(), &false.into()).unwrap();
    assert_eq!(device.swipes.load(Ordering::Relaxed), 1);
    assert_eq!(report.pages.len(), 2);
    assert_eq!(report.pages[0].nodes.len(), 2);
    let check = |rule| {
        report
            .checks
            .iter()
            .find(|c| c.threshold.rule == rule)
            .unwrap()
    };
    for (rule, n) in [
        (Touch, 2.),
        (Overlap, 4.),
        (Clipping, 2.),
        (Accessibility, 2.),
        (Contrast, 4.),
        (JsCrash, 1.),
        (NativeCrash, 0.),
        (Freeze, 0.),
    ] {
        assert_eq!(check(rule).value, Some(n), "{rule:?}")
    }
    assert_eq!(report.outcome, Some(QualityOutcome::Fail));
    assert_eq!(check(MemoryGrowthMiB).outcome, QualityOutcome::Unavailable);
    assert_eq!(check(JsCrash).outcome, QualityOutcome::Fail);
    assert!(report.violations.iter().all(|v| v.source.is_none()));
    report.bundle = "<script>demo()</script>".into();
    for format in [
        QualityFormat::Json,
        QualityFormat::Html,
        QualityFormat::Markdown,
    ] {
        let text = report::render(&report, format).unwrap();
        assert!(text.contains("JsCrash"));
        assert!(
            !text.contains("private input")
                && !text.contains("screenshot")
                && !text.contains("demo-device")
        );
        if format == QualityFormat::Json {
            assert!(serde_json::from_str::<serde_json::Value>(&text).is_ok())
        } else {
            assert!(!text.contains("<script>"))
        }
    }
}

#[test]
fn graphics_cancellation_between_commands_skips_the_screenshot() {
    let device = Mock::default();
    device.alive.store(true, Ordering::Relaxed);
    let result =
        crate::graphics::capture(&device, "demo-device", "org.demo", &device.captured_tree);
    assert!(
        matches!(result, Err(CoreError::ProcessFailed(message)) if message.contains("cancelled"))
    );
    assert_eq!(device.screenshots.load(Ordering::Relaxed), 0);
    let frame =
        crate::graphics::capture(&device, "demo-device", "org.demo", &false.into()).unwrap();
    assert_eq!(device.screenshots.load(Ordering::Relaxed), 1);
    assert!(frame.layout_only && !frame.steps.is_empty());
}

#[test]
fn cancellation_and_foreground_changes_prevent_input() {
    let device = Mock::default();
    device.lose_focus.store(true, Ordering::Relaxed);
    let mut request = request();
    request.settings.categories = vec![Ux];
    assert!(analyze(Some(&device), &request, &true.into()).is_err());
    assert!(!device.alive.load(Ordering::Relaxed));
    assert!(analyze(Some(&device), &request, &false.into()).is_err());
    assert_eq!(device.swipes.load(Ordering::Relaxed), 0);
}

#[test]
fn limits_are_inclusive_and_invalid_thresholds_fail_before_launch() {
    let mut settings = QualitySettings::default();
    settings.thresholds[0].pass_max = 100.;
    settings.thresholds[0].warn_max = 200.;
    let mut run = Run {
        report: Default::default(),
        settings: &settings,
    };
    for value in [100., 200., 201.] {
        run.check(Performance, ColdStartMs, Some(value), None)
    }
    let report = run.finish();
    assert_eq!(report.score, Some(50));
    assert_eq!(report.checks[1].outcome, QualityOutcome::Warning);
    settings.thresholds[0].pass_max = 201.;
    assert!(super::report::validate(&settings).is_err());
    settings.thresholds[0].pass_max = f64::NAN;
    assert!(super::report::validate(&settings).is_err());
}

#[test]
fn standalone_release_review_and_identity_check() {
    use std::{fs, io::Write};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let module = root.join("entry");
    fs::create_dir_all(module.join("src/main")).unwrap();
    fs::write(
        module.join("build-profile.json5"),
        "{buildOptionSet:[{name:'release',arkOptions:{obfuscation:{ruleOptions:{enable:true}}}}]}",
    )
    .unwrap();
    fs::write(
        module.join("src/main/module.json5"),
        "{module:{requestPermissions:[{name:'demo',usedScene:{}}]}}",
    )
    .unwrap();
    let mut r = request();
    r.project_root = root.to_owned();
    r.module_root = module;
    r.settings.categories = vec![Compliance];
    r.launch.module_name = Some("entry".into());
    let file = root.join("demo.hap");
    let mut archive = zip::ZipWriter::new(fs::File::create(&file).unwrap());
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    archive.start_file("module.json", options).unwrap();
    archive
        .write_all(br#"{"app":{"bundleName":"org.demo","debug":false},"module":{"name":"entry"}}"#)
        .unwrap();
    archive.start_file("resources/a.txt", options).unwrap();
    archive.write_all(b"demo").unwrap();
    archive.finish().unwrap();
    r.package = Some(file);
    let report = analyze(None, &r, &false.into()).unwrap();
    assert_eq!(
        report
            .checks
            .iter()
            .filter(|c| c.outcome == QualityOutcome::Pass)
            .count(),
        4
    );
    assert_eq!(report.outcome, Some(QualityOutcome::Warning));
    r.launch.bundle_name = "org.different".into();
    assert!(analyze(None, &r, &false.into()).is_err());
}

#[test]
fn manual_recording_never_restarts_or_sends_input() {
    let device = Mock::default();
    device.alive.store(true, Ordering::Relaxed);
    let mut r = request();
    r.settings.mode = QualityMode::Manual;
    r.settings.categories = vec![Ux];
    r.settings.manual_seconds = 1;
    let report = analyze(Some(&device), &r, &false.into()).unwrap();
    assert_eq!(report.pages.len(), 6);
    assert_eq!(device.swipes.load(Ordering::Relaxed), 0);
    assert_eq!(device.restarts.load(Ordering::Relaxed), 0);
}

#[test]
fn performance_checks_include_energy_red_lines() {
    let mut req = request();
    req.settings.categories = vec![Performance];
    let report = analyze(Some(&Mock::default()), &req, &false.into()).unwrap();
    for rule in [BackgroundLockMs, FrequentTimer, FrequentLocation] {
        let check = report
            .checks
            .iter()
            .find(|c| c.threshold.rule == rule)
            .unwrap();
        assert_eq!(check.outcome, QualityOutcome::Fail, "{rule:?}");
    }
}

#[test]
fn stop_keeps_alerts_without_fabricating_power_when_charging() {
    let target = ProfileTarget {
        device_id: "demo-device".into(),
        bundle_name: "org.demo".into(),
        pid: Some(7),
        kind: ProfileSampleKind::Energy,
    };
    let recorder =
        crate::energy::Recording::start(std::sync::Arc::new(Mock::default()), target).unwrap();
    assert_eq!(recorder.live()[0].alerts.len(), 3);
    let report = recorder.finish().unwrap();
    assert_eq!(report.kind, Some(ProfileSampleKind::Energy));
    assert_eq!(report.energy[0].background_lock_ms, Some(31_000));
    assert!(report.timeline.is_empty());
}

#[test]
fn local_manifest_checks_identify_constraints_and_exported_components() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut r = request();
    r.project_root = root.to_owned();
    r.module_root = root.join("entry");
    r.settings.categories = vec![Compatibility, Security];
    r.product = "default".into();
    std::fs::create_dir_all(r.module_root.join("src/main")).unwrap();
    std::fs::write(root.join("build-profile.json5"),r#"{app:{products:[{name:"default",compatibleSdkVersion:"6.0.0(20)",targetSdkVersion:18}]}}"#).unwrap();
    std::fs::write(r.module_root.join("src/main/module.json5"),r#"{module:{
        deviceTypes:["phone"],
        abilities:[{orientation:"portrait",exported:true},{exported:true,skills:[{actions:["ohos.want.action.home"]}]}],
        extensionAbilities:[{exported:true,permissions:["org.demo.permission"]}]
    }}"#).unwrap();
    let report = analyze(None, &r, &false.into()).unwrap();
    let value = |rule| {
        report
            .checks
            .iter()
            .find(|c| c.threshold.rule == rule)
            .unwrap()
            .value
    };
    assert_eq!(value(DeviceTypes), Some(0.));
    assert_eq!(value(FoldableLayout), Some(1.));
    assert_eq!(value(ApiRange), Some(1.));
    assert_eq!(value(UnprotectedAbilities), Some(1.));
    assert_eq!(value(UnprotectedExtensions), Some(0.));
}

#[test]
fn progress_reports_install_scenario_and_aggregation_in_order() {
    use std::sync::Mutex;
    let stages = Mutex::new(Vec::new());
    let report = analyze_with_progress(
        Some(&Mock::default()),
        &request(),
        &false.into(),
        &|stage| stages.lock().unwrap().push(stage),
    )
    .unwrap();
    assert!(report.score.is_some());
    assert_eq!(
        *stages.lock().unwrap(),
        vec![
            open_deveco_core::QualityStage::InstallCheck,
            open_deveco_core::QualityStage::ScenarioRun,
            open_deveco_core::QualityStage::DataAggregation,
        ]
    );
}

#[test]
fn reports_expose_category_scorecards() {
    let mut run = Run {
        report: Default::default(),
        settings: &QualitySettings::default(),
    };
    run.check(Performance, ColdStartMs, Some(2000.), None);
    run.check(Performance, JankPercent, Some(0.), None);
    run.check(Stability, JsCrash, Some(0.), None);
    let report = run.finish();
    let summaries = report.category_summaries();
    assert_eq!(summaries.len(), 6);
    let performance = summaries
        .iter()
        .find(|s| s.category == Performance)
        .unwrap();
    assert_eq!(performance.score, Some(75));
    assert_eq!(performance.outcome, QualityOutcome::Warning);
    let stability = summaries.iter().find(|s| s.category == Stability).unwrap();
    assert_eq!(stability.score, Some(100));
    assert_eq!(stability.outcome, QualityOutcome::Pass);
    let ux = summaries.iter().find(|s| s.category == Ux).unwrap();
    assert_eq!(ux.outcome, QualityOutcome::Unavailable);
    assert_eq!(ux.score, None);
}
