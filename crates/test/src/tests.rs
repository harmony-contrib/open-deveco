use super::*;
use open_deveco_core::{
    BuildArtifact, BuildTarget, DeviceInfo, ModuleKind, ModuleTargetInfo, ProductInfo,
    ToolchainSettings, plugin::CoverageSummary,
};

struct Host;
impl BuildService for Host {
    fn name(&self) -> &'static str {
        "mock"
    }
    fn sync_project(&self, _: &Path) -> CoreResult<()> {
        unreachable!()
    }
    fn build(&self, _: &Path, _: BuildTarget, _: bool) -> CoreResult<BuildArtifact> {
        unreachable!()
    }
}
impl DeviceService for Host {
    fn name(&self) -> &'static str {
        "mock"
    }
    fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
        Ok(vec![])
    }
    fn resolve_pid(&self, _: &str, _: &str) -> CoreResult<Option<u32>> {
        Ok(Some(431))
    }
    fn port_forward(&self, _: &str, local: &str, remote: &str) -> CoreResult<()> {
        assert!(local.starts_with("tcp:"));
        assert_eq!(remote, "ark:431@Debugger");
        Ok(())
    }
    fn remove_port_forward(&self, id: &str, local: &str, remote: &str) -> CoreResult<()> {
        self.port_forward(id, local, remote)
    }
    fn take_screenshot(&self, id: &str) -> CoreResult<open_deveco_core::DeviceScreen> {
        assert_eq!(id, "usb1");
        Ok(open_deveco_core::DeviceScreen {
            width: 1,
            height: 1,
            png: vec![1, 2, 3],
        })
    }
    fn dump_ui_layout(&self, id: &str) -> CoreResult<Vec<open_deveco_core::UiInspectorNode>> {
        assert_eq!(id, "usb1");
        Ok(vec![open_deveco_core::UiInspectorNode {
            text: "Hello".into(),
            ..Default::default()
        }])
    }
    fn install_packages(
        &self,
        id: &str,
        packages: &[std::path::PathBuf],
        replace: bool,
        flags: &[String],
    ) -> CoreResult<()> {
        assert!(replace && flags.is_empty());
        if packages.len() == 1 {
            return self.install_package(id, &packages[0]);
        }
        assert!(packages[0].ends_with("default/entry-signed.hap"));
        for p in &packages[1..packages.len() - 1] {
            assert!(p.ends_with("default/shared-signed.hsp"));
            fs::write(p.with_extension("installed"), "ok").map_err(failure)?;
        }
        self.install_package(id, packages.last().unwrap())
    }
    fn install_package(&self, id: &str, path: &Path) -> CoreResult<()> {
        assert_eq!(id, "usb1");
        assert!(path.ends_with("ohosTest/ui-signed.hap"));
        fs::write(path.with_extension("installed"), "ok").map_err(failure)
    }
}

impl open_deveco_core::DapService for Host {
    fn name(&self) -> &'static str {
        "mock"
    }
    fn start_session(
        &self,
        config: open_deveco_core::DebugSessionConfig,
    ) -> CoreResult<open_deveco_core::DebugSessionHandle> {
        if config.local_test {
            assert!(config.device_id.is_empty() && config.pid.is_none());
            assert_eq!(config.initial_breakpoints[0].line, 7);
        } else {
            assert_eq!(config.device_id, "usb1");
            assert_eq!(config.bundle_name, "org.demo");
            assert_eq!(config.pid, Some(431));
        }
        assert!(config.local_debug_port.is_some());
        assert_eq!(config.watches, ["count"]);
        Ok(open_deveco_core::DebugSessionHandle {
            session_id: "debug-test".into(),
        })
    }
    fn stop_session(&self, handle: &open_deveco_core::DebugSessionHandle) -> CoreResult<()> {
        assert_eq!(handle.session_id, "debug-test");
        Ok(())
    }
}

fn fixture() -> (tempfile::TempDir, TestRunRequest) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let module = root.join("features/app");
    for (kind, name) in [("test", "Math"), ("ohosTest/ets/test", "UI")] {
        let base = module.join("src").join(kind);
        fs::create_dir_all(&base).unwrap();
        fs::write(
            base.join("Demo.test.ets"),
            format!(
                r#"// describe("fake",() => {{}})
const sample = "it('not a test')";
describe(
   '{name}', () => {{
   it("adds", 0, () => {{}});
   it('断言', 0, () => {{}});
}});"#
            ),
        )
        .unwrap();
        fs::write(base.join("Ignored.ets"), "describe('ignored',()=>{});").unwrap();
    }
    let project = ProjectInfo {
        arkui_x: None,
        name: "project".into(),
        root,
        bundle_name: Some("org.demo".into()),
        modules: vec![ModuleInfo {
            name: "entry".into(),
            root: module,
            kind: ModuleKind::Entry,
            targets: vec![
                ModuleTargetInfo {
                    name: "default".into(),
                    apply_to_products: vec![],
                },
                ModuleTargetInfo {
                    name: "ohosTest".into(),
                    apply_to_products: vec![],
                },
            ],
            abilities: vec![],
            device_types: vec![],
        }],
        products: vec![ProductInfo {
            name: "demo".into(),
            ..Default::default()
        }],
        build_modes: vec![],
    };
    (
        dir,
        TestRunRequest {
            options: Default::default(),
            project,
            device_id: Some("usb1".into()),
            product: "demo".into(),
            debug: None,
            group: None,
            targets: vec![],
            coverage: false,
            toolchain: ToolchainSettings::default(),
        },
    )
}

#[test]
fn local_tests_skip_instrument_and_other_product_targets() {
    let (_dir, mut req) = fixture();
    let module = &mut req.project.modules[0];
    module.targets[0].apply_to_products = vec!["other".into()];
    module.targets.push(ModuleTargetInfo {
        name: "lite".into(),
        apply_to_products: vec![req.product.clone()],
    });
    let local = Plan {
        module: &req.project.modules[0],
        kind: TestKind::LocalTest,
        filter: None,
        selection: Default::default(),
    };
    let args = build_args(&req, &local).unwrap();
    assert!(args.iter().any(|arg| arg == "module=entry@lite"));
}

#[test]
fn discovers_both_source_sets_and_keeps_nested_ownership() {
    let (_dir, req) = fixture();
    fs::write(req.project.modules[0].root.join("src/test/Nested.test.ets"),r#"
        describe('outer',()=>{describe("inner",()=>{it("inside",0,()=>{});});it("outside",0,()=>{});});
    "#).unwrap();
    let tests = discover::discover(&req.project).unwrap();
    assert_eq!(tests.len(), 4);
    assert_eq!(
        tests[0].file,
        Path::new("features/app/src/test/Demo.test.ets")
    );
    assert_eq!(tests[0].line, 3);
    assert_eq!(tests[0].cases[1].line, 6);
    assert_eq!(tests[0].cases[1].name, "断言");
    assert_eq!(tests[1].cases[0].name, "outside");
    assert_eq!(tests[2].cases[0].name, "inside");
    assert_eq!(tests[3].kind, TestKind::OhosInstrumentTest);
    assert_eq!(plan(&req, &tests).unwrap().len(), 2);
    let mut req = req;
    req.coverage = true;
    let toolbar = plan(&req, &tests).unwrap();
    assert_eq!(toolbar.len(), 1);
    assert_eq!(toolbar[0].kind, TestKind::LocalTest);
    assert!(toolbar[0].filter.is_none());
    req.group = Some(("entry".into(), TestKind::OhosInstrumentTest));
    let explicit = plan(&req, &tests).unwrap();
    assert_eq!(explicit.len(), 1);
    assert_eq!(explicit[0].kind, TestKind::OhosInstrumentTest);
}

#[test]
fn reports_map_failures_to_project_frames_not_dependency_paths() {
    let (_dir, req) = fixture();
    let mut parser = output::Parser::new(&req.project.root, "entry", TestKind::LocalTest);
    let mut results = vec![];
    for line in [
        "class=Math",
        "test=adds",
        "result=Success",
        "test=断言",
        "Error in 断言, expect 3 equals 5",
        "at fn (oh_modules/code.js:3:1)",
        "at f (features/app/src/test/Demo.test.ets:7:19)",
        "result=Failure",
    ] {
        results.extend(parser.line(line));
    }
    assert_eq!(results[0].status, TestStatus::Passed);
    assert_eq!(results[1].status, TestStatus::Failed);
    assert_eq!(
        results[1].location,
        Some(("features/app/src/test/Demo.test.ets".into(), 7, 19))
    );
    assert!(results[1].message.contains("expect 3"));
    let xml = r#"<testsuite name="Math"><testcase name="a" time="0.012"><skipped/></testcase><testcase classname="Math" name="b"><failure message="x &amp; y">at f (features/app/src/test/Demo.test.ets:6:1)</failure></testcase></testsuite>"#;
    let cases = parser.junit(xml).unwrap();
    assert_eq!(cases[0].duration_ms, Some(12));
    assert_eq!(cases[0].status, TestStatus::Skipped);
    assert_eq!(cases[1].status, TestStatus::Failed);
    assert!(cases[1].message.contains("x & y"));
    assert_eq!(cases[1].location.as_ref().unwrap().1, 6);
    assert!(parser.junit("<testsuite>").is_err());
}

#[test]
fn streams_status_transitions_and_preserves_stack_details() {
    let mut parser = output::Parser::new(Path::new("."), "entry", TestKind::OhosInstrumentTest);
    let mut states = vec![];
    for line in [
        "OHOS_REPORT_STATUS: class=UI",
        "OHOS_REPORT_STATUS: test=click",
        "OHOS_REPORT_STATUS_CODE: 1",
        "OHOS_REPORT_STATUS: stack=assertion failed",
        "  detail",
        "OHOS_REPORT_STATUS_CODE: -2",
        "OHOS_REPORT_STATUS: test=ignore",
        "OHOS_REPORT_STATUS_CODE: -3",
        "[ PASS ] UI#another (42 ms)",
    ] {
        states.extend(parser.line(line));
    }
    assert_eq!(
        states.iter().map(|r| r.status).collect::<Vec<_>>(),
        [
            TestStatus::Running,
            TestStatus::Failed,
            TestStatus::Skipped,
            TestStatus::Passed
        ]
    );
    assert_eq!(states[1].message, "assertion failed\ndetail");
    let timed = parser.line("OHOS_REPORT_STATUS: consuming=23").unwrap();
    assert_eq!(timed.duration_ms, Some(23));
    assert_eq!(timed.id, states[3].id);
    assert_eq!(states[3].duration_ms, Some(42));
    assert_eq!(output::clean("\x1b[91mError\x1b[0m"), "Error");
}

#[test]
fn coverage_uses_executable_lines_and_individual_branch_results() {
    let (_dir, req) = fixture();
    let root = &req.project.root;
    let module = &req.project.modules[0].root;
    let lcov = "SF:src/test/Demo.test.ets\nDA:5,2\nDA:6,0\nBRDA:5,0,0,2\nBRDA:5,0,1,-\nend_of_record\nSF:missing.ets\nDA:1,1";
    let files = coverage::lcov(root, module, lcov).unwrap();
    assert_eq!(files.len(), 1);
    let totals = CoverageSummary::of(&files);
    assert_eq!(totals.lines.covered, 1);
    assert_eq!(totals.branches.total, 2);
    assert_eq!(files[0].target_line(), Some(5));
    let istanbul = r#"{"src/test/Demo.test.ets":{"statementMap":{"1":{"start":{"line":5}},"2":{"start":{"line":6}}},"s":{"1":2,"2":0},"branchMap":{"1":{"line":5}},"b":{"1":[2,0]}}}"#;
    assert_eq!(coverage::json(root, module, istanbul).unwrap(), files);
    let hvigor = r#"{"files":[{"path":"src/test/Demo.test.ets","summary":{"lines":{"executedLineCount":[-1,1,1,1,0,0,-1]}},"functions":[{"branches":[{"startLoc":{"line":2},"trueCount":1,"falseCount":0}]}]}]}"#;
    let summary = coverage::json(root, module, hvigor).unwrap()[0].summary();
    assert_eq!((summary.lines.covered, summary.lines.total), (3, 5));
    assert_eq!((summary.branches.covered, summary.branches.total), (1, 2));
    assert!(coverage::lcov(root, module, "SF:src/test/Demo.test.ets\nDA:bad").is_err());
}

#[test]
fn imports_ci_coverage_with_path_mapping_validation_and_merging() {
    use open_deveco_core::plugin::CoverageImportError;
    let (_dir, req) = fixture();
    let root = &req.project.root;
    let runner = HypiumRunner::new(Arc::new(Host), Arc::new(Host), Arc::new(Host));
    let write = |name: &str, body: &str| {
        let path = root.join(name);
        fs::write(&path, body).unwrap();
        path
    };

    let lcov = r#"SF:/home/runner/work/demo/demo/features/app/src/test/Demo.test.ets
DA:5,2
DA:6,0
BRDA:5,0,0,1
BRDA:5,0,1,-
FN:5,run
FNDA:2,run
end_of_record
SF:src/test/Ignored.ets
DA:1,1
end_of_record
SF:/ci/generated/missing.ets
DA:1,0
end_of_record
"#;
    let imported = runner
        .import_coverage(&req.project, &write("ci-lcov.info", lcov))
        .unwrap();
    assert_eq!(
        imported.unmapped,
        vec!["/ci/generated/missing.ets".to_owned()]
    );
    assert_eq!(imported.files.len(), 2);
    let demo = imported
        .files
        .iter()
        .find(|file| file.path == "features/app/src/test/Demo.test.ets")
        .unwrap();
    let summary = demo.summary();
    assert_eq!((summary.lines.covered, summary.lines.total), (1, 2));
    assert_eq!((summary.branches.covered, summary.branches.total), (1, 2));
    assert_eq!((summary.functions.covered, summary.functions.total), (1, 1));
    assert_eq!(demo.target_line(), Some(5));
    assert!(
        imported
            .files
            .iter()
            .any(|file| file.path == "features/app/src/test/Ignored.ets")
    );

    let absolute = root.join("features/app/src/test/Demo.test.ets");
    let absolute_lcov = format!(
        "SF:{}\nDA:5,1\nend_of_record\n",
        absolute.display().to_string().replace('\\', "/")
    );
    let imported = runner
        .import_coverage(&req.project, &write("absolute.info", &absolute_lcov))
        .unwrap();
    assert_eq!(
        imported.files[0].path,
        "features/app/src/test/Demo.test.ets"
    );
    assert!(imported.unmapped.is_empty());

    let hvigor = r#"{"files":[{"path":"src/test/Demo.test.ets","summary":{"lines":{"executedLineCount":[-1,1,1,1,0,0,-1]}},"functions":[{"name":"run","startLoc":{"line":5},"count":2,"branches":[{"startLoc":{"line":5},"trueCount":1,"falseCount":0}]}]}]}"#;
    let imported = runner
        .import_coverage(&req.project, &write("coverageReport.json", hvigor))
        .unwrap();
    let summary = imported.files[0].summary();
    assert_eq!((summary.lines.covered, summary.lines.total), (3, 5));
    assert_eq!((summary.branches.covered, summary.branches.total), (1, 2));
    assert_eq!(
        imported.files[0].path,
        "features/app/src/test/Demo.test.ets"
    );

    let istanbul = r#"{"features/app/src/test/Demo.test.ets":{"statementMap":{"1":{"start":{"line":5}}},"s":{"1":2},"fnMap":{"0":{"name":"run","decl":{"start":{"line":5}}}},"f":{"0":2}}}"#;
    let imported = runner
        .import_coverage(&req.project, &write("coverage-final.json", istanbul))
        .unwrap();
    assert_eq!(imported.files[0].summary().lines.covered, 1);
    assert_eq!(imported.files[0].summary().functions.covered, 1);

    let cobertura = r#"<?xml version="1.0"?><coverage><packages><package name="p"><classes><class name="demo" filename="features/app/src/test/Demo.test.ets"><methods><method name="run"><lines><line number="5" hits="2"/></lines></method></methods><lines><line number="5" hits="2" branch="true" condition-coverage="50% (1/2)"/><line number="6" hits="0"/></lines></class></classes></package></packages></coverage>"#;
    let imported = runner
        .import_coverage(&req.project, &write("coverage.xml", cobertura))
        .unwrap();
    let summary = imported.files[0].summary();
    assert_eq!((summary.lines.covered, summary.lines.total), (1, 2));
    assert_eq!((summary.branches.covered, summary.branches.total), (1, 2));
    assert_eq!(summary.functions.covered, 1);

    let merged = "SF:src/test/Demo.test.ets\nDA:5,1\nDA:6,1\nend_of_record\nSF:src/test/Demo.test.ets\nDA:6,3\nend_of_record\n";
    let imported = runner
        .import_coverage(&req.project, &write("merged.info", merged))
        .unwrap();
    assert_eq!(imported.files.len(), 1);
    assert_eq!(
        imported.files[0]
            .lines
            .iter()
            .map(|line| (line.line, line.hits))
            .collect::<Vec<_>>(),
        [(5, 1), (6, 3)]
    );

    assert_eq!(
        runner
            .import_coverage(&req.project, &write("plain.txt", "not a report"))
            .unwrap_err(),
        CoverageImportError::UnsupportedFormat
    );
    assert_eq!(
        runner
            .import_coverage(&req.project, &write("empty.info", ""))
            .unwrap_err(),
        CoverageImportError::EmptyReport
    );
    assert!(matches!(
        runner
            .import_coverage(
                &req.project,
                &write("broken.info", "SF:src/test/Demo.test.ets\nDA:bad"),
            )
            .unwrap_err(),
        CoverageImportError::InvalidReport(_)
    ));
    assert!(matches!(
        runner
            .import_coverage(&req.project, &write("broken.json", "{\"files\":"))
            .unwrap_err(),
        CoverageImportError::InvalidReport(_)
    ));
    assert!(matches!(
        runner
            .import_coverage(&req.project, &write("broken.xml", "<coverage>"))
            .unwrap_err(),
        CoverageImportError::InvalidReport(_)
    ));
    assert_eq!(
        runner
            .import_coverage(
                &req.project,
                &write("missing.info", "SF:/ci/missing.ets\nDA:1,1"),
            )
            .unwrap_err(),
        CoverageImportError::NoMatchingSources
    );
    assert_eq!(
        runner
            .import_coverage(
                &req.project,
                &write("escape.info", "SF:../escape.ets\nDA:1,1"),
            )
            .unwrap_err(),
        CoverageImportError::NoMatchingSources
    );
    assert!(matches!(
        runner
            .import_coverage(&req.project, &root.join("absent.info"))
            .unwrap_err(),
        CoverageImportError::Unreadable(_)
    ));
    assert!(matches!(
        runner
            .import_coverage(&req.project, &root.join("features"))
            .unwrap_err(),
        CoverageImportError::Unreadable(_)
    ));
}

#[test]
fn rejects_invalid_filters_and_unknown_requests_before_execution() {
    let (_dir, mut req) = fixture();
    let suites = discover::discover(&req.project).unwrap();
    let mut id = suites[1].id(None);
    id.case = Some("x;exit".into());
    assert!(scope(&id).is_err());
    req.targets.push(id);
    assert!(plan(&req, &suites).is_err());
    req.product = "../elsewhere".into();
    assert!(plan(&req, &suites).is_err());
}

#[cfg(unix)]
fn script(root: &Path, name: &str, src: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let file = root.join(name);
    fs::write(&file, format!("#!/bin/sh\nset -eu\n{src}")).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
    file.display().to_string()
}

#[cfg(unix)]
#[test]
fn local_report_overrides_successful_exit_and_stale_reports_are_ignored() {
    let (_dir, mut req) = fixture();
    let runner = HypiumRunner::new(Arc::new(Host), Arc::new(Host), Arc::new(Host));
    let suites = runner.discover(&req.project).unwrap();
    req.targets = vec![suites[0].id(Some(&suites[0].cases[0]))];
    req.toolchain.hvigorw_path = Some(script(
        &req.project.root,
        "wrapper",
        r#"
case "$*" in *"module=entry@default"*"test"*"scope=Math#adds"*) ;; *) exit 1;; esac
d=features/app/.test/demo/intermediates/test/coverage_data
mkdir -p "$d"
printf 'class=Math\ntest=adds\nassert message\nresult=Failure\n' > "$d/test_result.txt"
echo BUILD SUCCESSFUL"#,
    ));
    let report = runner
        .run(&req, &AtomicBool::new(false), &mut |_| {})
        .unwrap();
    assert_eq!(report.results[0].status, TestStatus::Failed);
    assert!(report.errors.is_empty());
    req.toolchain.hvigorw_path = Some(script(&req.project.root, "empty", "exit 0"));
    let report = runner
        .run(&req, &AtomicBool::new(false), &mut |_| {})
        .unwrap();
    assert!(report.results.is_empty() && !report.errors.is_empty());
}

#[cfg(unix)]
#[test]
fn instrument_installs_the_selected_target_and_routes_exact_scope() {
    let (_dir, mut req) = fixture();
    let runner = HypiumRunner::new(Arc::new(Host), Arc::new(Host), Arc::new(Host));
    let s = &runner.discover(&req.project).unwrap()[1];
    req.targets = vec![s.id(Some(&s.cases[0]))];
    fs::write(
        req.project.modules[0]
            .root
            .join("src/ohosTest/module.json5"),
        "{module:{name:'entry_test'}}",
    )
    .unwrap();
    req.toolchain.hvigorw_path = Some(script(
        &req.project.root,
        "wrapper",
        r#"
case "$*" in
  *"module=entry@default"*"assembleHap"*) d=features/app/build/demo/outputs/default; mkdir -p "$d"; echo main > "$d/entry-signed.hap"; exit 0;;
  *"module=shared@default"*"assembleHsp"*"coverage=true"*) d=shared/build/demo/outputs/default; mkdir -p "$d"; echo shared > "$d/shared-signed.hsp"; exit 0;;
  *"module=entry@ohosTest"*"assembleHap"*) ;; *) exit 1;; esac
d=features/app/build/demo/outputs/ohosTest
mkdir -p "$d"
echo test > "$d/ui-signed.hap""#,
    ));
    req.toolchain.hdc_path = Some(script(
        &req.project.root,
        "device",
        r#"
test -e features/app/build/demo/outputs/ohosTest/ui-signed.installed
test "$*" = "-t usb1 shell aa test -b org.demo -m entry_test -s unittest OpenHarmonyTestRunner -s class UI#adds -w 300000"
printf 'OHOS_REPORT_STATUS: class=UI\nOHOS_REPORT_STATUS: test=adds\nOHOS_REPORT_STATUS_CODE: 0\n'"#,
    ));
    let report = runner
        .run(&req, &AtomicBool::new(false), &mut |_| {})
        .unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.results[0].status, TestStatus::Passed);
    req.debug = Some(open_deveco_core::DebugSessionConfig {
        watches: vec!["count".into()],
        ..Default::default()
    });
    req.toolchain.hdc_path = Some(script(
        &req.project.root,
        "debug",
        r#"
case "$*" in *"class UI#adds"*"-D") ;; *) exit 1;; esac
echo "[PASS] UI#adds (20 ms)""#,
    ));
    let mut attached = false;
    let report = runner
        .run(&req, &AtomicBool::new(false), &mut |event| {
            if let TestEvent::DebugStarted(h) = event {
                attached = h.session_id == "debug-test"
            }
        })
        .unwrap();
    assert!(attached && report.errors.is_empty(), "{:?}", report.errors);
    req.device_id = None;
    assert!(
        !runner
            .run(&req, &AtomicBool::new(false), &mut |_| {})
            .unwrap()
            .errors
            .is_empty()
    );
}

#[cfg(unix)]
#[test]
fn cancellation_stops_the_active_process_group() {
    let (_dir, req) = fixture();
    let program = script(&req.project.root, "wait", "echo ready; sleep 30");
    let cancel = AtomicBool::new(false);
    let start = std::time::Instant::now();
    assert!(
        process::run(&req, Path::new(&program), &[], &cancel, |_| cancel
            .store(true, Ordering::Release))
        .is_err()
    );
    assert!(start.elapsed().as_secs() < 5);
}

#[test]
fn module_groups_select_one_source_set_and_respect_cancellation() {
    let (_dir, mut req) = fixture();
    let runner = HypiumRunner::new(Arc::new(Host), Arc::new(Host), Arc::new(Host));
    req.group = Some(("entry".into(), TestKind::LocalTest));
    let suites = runner.discover(&req.project).unwrap();
    let groups = plan(&req, &suites).unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].kind, TestKind::LocalTest);
    assert!(groups[0].filter.is_none());
    let report = runner
        .run(&req, &AtomicBool::new(true), &mut |_| {
            panic!("cancelled before launch")
        })
        .unwrap();
    assert!(report.cancelled && report.results.is_empty());
    req.group = Some(("entry".into(), TestKind::OhosInstrumentTest));
    req.device_id = None;
    let report = runner
        .run(&req, &AtomicBool::new(false), &mut |_| {})
        .unwrap();
    assert!(report.errors[0].contains("Select a device"));
}

#[test]
fn local_status_log_buffers_partial_frames_and_maps_device_paths() {
    let (_dir, req) = fixture();
    let module = &req.project.modules[0];
    let mut parser = output::Parser::new(&req.project.root, "entry", TestKind::LocalTest);
    parser.module_root = &module.root;
    let base = module
        .root
        .join(".test/demo/intermediates/test/coverage_data");
    fs::create_dir_all(&base).unwrap();
    let path = base.join("coverage.log");
    let mut log = reports::LocalLog::default();
    let start = SystemTime::UNIX_EPOCH;
    let first = "a/JSAPP: OHOS_REPORT_STATUS: class=Math\na/JSAPP: OHOS_REPORT_STATUS: test=adds\na/JSAPP: OHOS_REPORT_STATUS_CODE: 1\na/JSAPP: OHOS_REPORT_STATUS: sta";
    fs::write(&path, first).unwrap();
    let begin = log.read(&req, module, start, &mut parser).unwrap();
    assert_eq!(begin.len(), 1);
    assert_eq!(begin[0].status, TestStatus::Running);
    fs::write(path,format!("{first}ck=at main (entry|entry|1.0.0|src/test/Demo.test.ts:6:8)\na/JSAPP: OHOS_REPORT_STATUS_CODE: -2\na/JSAPP: OHOS_REPORT_STATUS: consuming=17\n")).unwrap();
    let end = log.read(&req, module, start, &mut parser).unwrap();
    assert_eq!(end.last().unwrap().duration_ms, Some(17));
    assert_eq!(
        end[0].location,
        Some(("features/app/src/test/Demo.test.ets".into(), 6, 8))
    );
    assert!(
        log.read(&req, module, start, &mut parser)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn generated_suites_register_once_and_follow_the_selected_export() {
    let (_dir, req) = fixture();
    let module = &req.project.modules[0].root;
    fs::create_dir_all(module.join("src/main/ets")).unwrap();
    let src = module.join("src/main/ets/Sample.ets");
    fs::write(&src,"export function add(v: number): number {return v + 1;}\nexport class Calc {\n  sum(n: number): number {return n;}\n  private noop(): void {}\n}\n").unwrap();
    let list = module.join("src/test/List.test.ets");
    fs::write(
        &list,
        "export default function tests() {\n  existing();\n}\n",
    )
    .unwrap();
    let generated = generate::create(&req.project, &src, 1, TestKind::LocalTest, false).unwrap();
    assert_eq!(
        generated.with_file_name("List.test.ets"),
        open_deveco_core::path::normalize_workspace_path(&list)
    );
    let text = fs::read_to_string(&generated).unwrap();
    assert!(text.contains("import { add } from '../main/ets/Sample'"));
    assert!(text.contains("v: number"), "{text}");
    assert!(text.contains("expect(add).not().assertUndefined()"));
    let original = fs::read_to_string(&list).unwrap();
    assert!(original.contains("addTest();") && original.contains("existing();"));
    assert!(generate::create(&req.project, &src, 1, TestKind::LocalTest, false).is_err());
    assert_eq!(original, fs::read_to_string(&list).unwrap());
    let mock = generate::create(&req.project, &src, 3, TestKind::OhosInstrumentTest, true).unwrap();
    assert!(mock.ends_with("src/ohosTest/ets/test/CalcMockTest.test.ets"));
    let text = fs::read_to_string(mock).unwrap();
    assert!(
        text.contains("MockCalc")
            && text.contains("sum(n: number): number {")
            && text.contains("this.sumCalls += 1;")
            && !text.contains("noop")
    );
    assert!(
        discover::discover(&req.project)
            .unwrap()
            .iter()
            .any(|s| s.name == "CalcMockTest")
    );
}

#[test]
fn exports_are_escaped_unique_and_never_replace_a_report() {
    let (_dir, req) = fixture();
    use open_deveco_core::TestReportFormat::*;
    let id = discover::discover(&req.project).unwrap()[0].id(None);
    let cases = [TestResult {
        id,
        status: TestStatus::Failed,
        duration_ms: Some(1510),
        message: "<script>&\u{1}".into(),
        location: None,
    }];
    let first = export::write(&req.project, &cases, JunitXml).unwrap();
    let second = export::write(&req.project, &cases, JunitXml).unwrap();
    assert_ne!(first, second);
    let xml = fs::read_to_string(first).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    assert_eq!(doc.root_element().attribute("failures"), Some("1"));
    assert_eq!(
        doc.descendants()
            .find(|n| n.has_tag_name("failure"))
            .unwrap()
            .text(),
        Some("<script>&")
    );
    let html = fs::read_to_string(export::write(&req.project, &cases, Html).unwrap()).unwrap();
    assert!(html.contains("&lt;script&gt;&amp;") && !html.contains("<script>"));
}

#[test]
fn device_coverage_maps_merges_and_filters_original_lines() {
    let (_dir, req) = fixture();
    let root = &req.project.root;
    let module = &req.project.modules[0];
    let map = r#"{"build/a.ts":{"version":3,"names":[],"sources":["features/app/src/test/Demo.test.ets"],"mappings":"AACA;AACA"}}"#;
    let out = coverage::map_lcov("SF:build/a.ts\nDA:1,1\nDA:2,0\nend_of_record\n", map).unwrap();
    let mut files = coverage::lcov(root, &module.root, &out).unwrap();
    files.extend(coverage::json(root,&module.root,r#"{"src/test/Demo.test.ets":{"functions":[{"regions":[{"startLoc":{"line":3},"endLoc":{"line":4},"count":4}]}]}}"#).unwrap());
    coverage::merge(&mut files);
    assert_eq!(files.len(), 1);
    assert_eq!(
        files[0]
            .lines
            .iter()
            .map(|l| (l.line, l.hits))
            .collect::<Vec<_>>(),
        [(2, 1), (3, 4), (4, 4)]
    );
    fs::write(
        root.join("coverage-filter.json"),
        "{include:['src/test'],exclude:['**/Demo.test.ets']}",
    )
    .unwrap();
    instrument::Filter::read(root, module)
        .unwrap()
        .apply(&req, module, &mut files);
    assert!(files.is_empty());
}

#[cfg(unix)]
fn coverage_fixture() -> (tempfile::TempDir, HypiumRunner, TestRunRequest) {
    let (_dir, mut req) = fixture();
    let runner = HypiumRunner::new(Arc::new(Host), Arc::new(Host), Arc::new(Host));
    let suite = &runner.discover(&req.project).unwrap()[1];
    req.targets = vec![suite.id(Some(&suite.cases[0]))];
    req.coverage = true;
    fs::write(
        req.project.modules[0]
            .root
            .join("src/ohosTest/module.json5"),
        "{module:{name:'entry_test'}}",
    )
    .unwrap();
    req.toolchain.hvigorw_path = Some(script(
        &req.project.root,
        "wrapper",
        r#"
case "$*" in
  *"module=entry@default"*"assembleHap"*) d=features/app/build/demo/outputs/default; mkdir -p "$d"; echo main > "$d/entry-signed.hap"; exit 0;;
  *"module=shared@default"*"assembleHsp"*"coverage=true"*) d=shared/build/demo/outputs/default; mkdir -p "$d"; echo shared > "$d/shared-signed.hsp"; exit 0;;
  *"module=entry@ohosTest"*"assembleHap"*"ohos-test-coverage=true"*) ;; *) exit 1;; esac
d=features/app/build/demo/outputs/ohosTest
mkdir -p "$d"
echo test > "$d/ui-signed.hap""#,
    ));
    req.toolchain.hdc_path = Some(script(
        &req.project.root,
        "device",
        r#"
case "$*" in
  *"class UI#adds"*"-s coverage true")
    printf 'SF:src/test/Demo.test.ets\nDA:2,1\nend_of_record\n' > sandbox
    echo "[PASS] UI#adds (5 ms)";;
  *"class UI#断言"*"-s coverage true") echo "[PASS] UI#断言 (5 ms)";;
  "-t usb1 shell -b org.demo "*"stat -c "*data/storage/el2/base/js_coverage.json*)
    if [ -f sandbox ]; then echo "$(wc -c < sandbox | tr -d ' '):100:2026-01-01 11:34:00.555"; else echo absent; fi;;
  "-t usb1 file recv -b org.demo /data/storage/el2/base/js_coverage.json "*)
    cp sandbox "$8"
    echo pull >> transfers
    if [ -f replace ]; then echo newer >> sandbox; fi;;
  *) exit 1;;
esac"#,
    ));
    (_dir, runner, req)
}

#[cfg(unix)]
#[test]
fn instrument_coverage_uses_the_target_sandbox_and_preserves_selected_scope() {
    let (_dir, runner, req) = coverage_fixture();
    let outline = req.project.modules[0]
        .root
        .join(".test/demo/intermediates/ohosTest/init_coverage.json");
    fs::create_dir_all(outline.parent().unwrap()).unwrap();
    fs::write(&outline, "stale").unwrap();
    fs::File::open(outline)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH)
        .unwrap();
    let report = runner
        .run(&req, &AtomicBool::new(false), &mut |_| {})
        .unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.coverage[0].lines[0].hits, 1);
}

#[cfg(unix)]
#[test]
fn instrument_case_without_new_report_does_not_count_previous_hits() {
    let (dir, runner, mut req) = coverage_fixture();
    let suite = &runner.discover(&req.project).unwrap()[1];
    req.targets.push(suite.id(Some(&suite.cases[1])));
    let report = runner
        .run(&req, &AtomicBool::new(false), &mut |_| {})
        .unwrap();
    assert_eq!(report.results.len(), 2);
    assert_eq!(report.errors.len(), 1);
    assert!(report.errors[0].contains("did not update js_coverage.json"));
    assert_eq!(report.coverage[0].lines[0].hits, 1);
    assert_eq!(
        fs::read_to_string(dir.path().join("transfers")).unwrap(),
        "pull\n"
    );
    assert!(dir.path().join("sandbox").is_file());
}

#[cfg(unix)]
#[test]
fn instrument_rejects_report_replaced_during_transfer() {
    let (dir, runner, req) = coverage_fixture();
    fs::write(dir.path().join("replace"), "").unwrap();
    let report = runner
        .run(&req, &AtomicBool::new(false), &mut |_| {})
        .unwrap();
    assert_eq!(report.results.len(), 1);
    assert!(report.coverage.is_empty());
    assert!(!report.errors.is_empty());
}

#[cfg(unix)]
#[test]
fn local_debug_attaches_only_after_the_selected_previewer_is_listening() {
    let (_dir, mut req) = fixture();
    let runner = HypiumRunner::new(Arc::new(Host), Arc::new(Host), Arc::new(Host));
    let suite = &runner.discover(&req.project).unwrap()[0];
    req.device_id = None;
    req.targets = vec![suite.id(None)];
    req.debug = Some(open_deveco_core::DebugSessionConfig {
        initial_breakpoints: vec![open_deveco_core::SourceBreakpoint {
            file: req.project.root.join(&suite.file),
            line: 7,
            ..Default::default()
        }],
        watches: vec!["count".into()],
        ..Default::default()
    });
    req.toolchain.hvigorw_path = Some(script(
        &req.project.root,
        "local",
        r#"
test -n "$OPEN_DEVECO_HYPIUM_PORT"
case "$NODE_OPTIONS" in *'--require='*'local-test.cjs'*) ;; *) exit 1;; esac
d=features/app/.test/demo/intermediates/test/coverage_data
mkdir -p "$d"
echo "Init tcp websocket $OPEN_DEVECO_HYPIUM_PORT" > "$d/coverage.log"
# Like Previewer, keep the process alive until the debugger attaches.
i=0
while [ ! -f debug-attached ]; do
    if [ "$i" -ge 250 ]; then
        echo "Timed out waiting for debugger attachment" >&2
        exit 1
    fi
    i=$((i + 1))
    sleep 0.02
done
echo "[PASS] Math#adds (2 ms)"
"#,
    ));
    let mut attached = 0;
    let report = runner
        .run(&req, &AtomicBool::new(false), &mut |ev| {
            if let TestEvent::DebugStarted(handle) = ev {
                attached += 1;
                fs::write(req.project.root.join("debug-attached"), handle.session_id).unwrap();
            }
        })
        .unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(attached, 1);
}

#[test]
fn imported_hypium_aliases_and_const_masks_keep_hierarchy_and_ignore_lookalikes() {
    let (_dir, req) = fixture();
    let path = req.project.modules[0].root.join("src/test");
    fs::write(path.join("Sample.ts"),r#"
        import { describe as suite, it as check, xdescribe, xit, TestType as Type, Size, Level } from '@ohos/hypium';
        const title='checkout';
        const labels=Type.FUNCTION | Size.SMALLTEST | Level.LEVEL0;
        suite(title,()=>{
            check('ok', labels, ()=>{check("not registered",0,()=>{});});
            suite("nested",()=>{
                xit.reason("later")("ignored",Type.SECURITY|Level.LEVEL4,()=>{});
            });
            xdescribe("hidden",()=>{
                suite("inner",()=>{check("under skip",0x02020002,()=>{});});
            });
            sample.check('member',0,()=>{});
            function local(check: Function) { check("shadowed",0,()=>{}); }
            suite(dynamic(),()=>{check("wrong parent",0,()=>{});});
        });
    "#).unwrap();
    fs::write(
        path.join("Foo.spec.ts"),
        r#"
        import {describe,it} from "unrelated";
        describe("wrong",()=>it("wrong",0,()=>{}));
    "#,
    )
    .unwrap();
    fs::write(
        path.join("More.spec.js"),
        r#"
        import * as h from "@ohos/hypium";
        h.describe("namespaced",()=>h.it("ok", h.TestType.POWER, ()=>{}));
    "#,
    )
    .unwrap();
    let suites = discover::discover(&req.project).unwrap();
    let cases = |name: &str| suites.iter().find(|s| s.qualified_name() == name).unwrap();
    assert_eq!(suites.len(), 7, "{suites:?}");
    let direct = cases("checkout");
    assert_eq!(direct.cases.len(), 1);
    let ok = &direct.cases[0];
    assert_eq!(ok.test_type.as_deref(), Some("function"));
    assert_eq!(ok.size.as_deref(), Some("small"));
    assert_eq!(ok.level.as_deref(), Some("0"));
    assert!(!ok.skipped);
    let nested = cases("checkout.nested");
    assert_eq!(nested.parents, ["checkout"]);
    assert_eq!(nested.id(None).suite, "checkout.nested");
    assert!(nested.cases[0].skipped);
    assert_eq!(nested.cases[0].test_type.as_deref(), Some("security"));
    assert_eq!(nested.cases[0].level.as_deref(), Some("4"));
    let inner = cases("checkout.hidden.inner");
    assert!(inner.skipped && inner.cases[0].skipped);
    assert_eq!(inner.cases[0].test_type.as_deref(), Some("performance"));
    assert_eq!(inner.cases[0].size.as_deref(), Some("medium"));
    assert_eq!(inner.cases[0].level.as_deref(), Some("1"));
    assert_eq!(
        cases("namespaced").cases[0].test_type.as_deref(),
        Some("power")
    );
}

#[test]
fn selected_skipped_cases_publish_source_locations_without_installing_or_spawning() {
    let (_dir, mut req) = fixture();
    let path = req.project.modules[0]
        .root
        .join("src/ohosTest/ets/test/Skip.test.ets");
    fs::write(path, r#"xdescribe('skip',()=>{xit('wait',0,()=>{});});"#).unwrap();
    let runner = HypiumRunner::new(Arc::new(Host), Arc::new(Host), Arc::new(Host));
    let suites = runner.discover(&req.project).unwrap();
    let skipped = suites.iter().find(|s| s.name == "skip").unwrap();
    req.targets = vec![skipped.id(None), skipped.id(Some(&skipped.cases[0]))];
    req.device_id = None;
    let report = runner
        .run(&req, &AtomicBool::new(false), &mut |_| {})
        .unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.results.len(), 1);
    assert_eq!(report.results[0].status, TestStatus::Skipped);
    assert_eq!(
        report.results[0].location,
        Some((skipped.file.clone(), 1, 1))
    );
}

#[test]
fn instrument_options_quote_punctuation_and_reject_broader_or_unsafe_filters() {
    let (_dir, mut req) = fixture();
    let root = req.project.modules[0].root.join("src/ohosTest");
    let manifest = root.join("module.json5");
    fs::write(
        &manifest,
        "{module:{testRunner:{name:'CustomRunner',srcPath:'test.ets'}}}",
    )
    .unwrap();
    fs::write(
        root.join("ets/test/Tags.test.ets"),
        r#"
        describe("HTTP: path",()=>{
            it("read/write (user's)",TestType.FUNCTION | Size.SMALLTEST | Level.LEVEL0,()=>{});
            it("skip",TestType.FUNCTION | Size.SMALLTEST | Level.LEVEL1,()=>{});
        });
    "#,
    )
    .unwrap();
    let suites = discover::discover(&req.project).unwrap();
    req.options.test_type = Some("function".into());
    req.options.size = Some("small".into());
    req.options.level = Some("0".into());
    req.options.random = true;
    req.options.stress = Some(3);
    req.options.timeout_ms = Some(7100);
    req.options.capture_failures = true;
    let plans = plan(&req, &suites).unwrap();
    assert_eq!(plans.len(), 1);
    let app = Instrument {
        build_started: SystemTime::UNIX_EPOCH,
        device: "usb1".into(),
        bundle: "org.demo".into(),
        module: "entry_test".into(),
    };
    assert_eq!(
        app.args(&plans[0]),
        [
            "-t",
            "usb1",
            "shell",
            "aa",
            "test",
            "-b",
            "org.demo",
            "-m",
            "entry_test",
            "-s",
            "unittest",
            "CustomRunner",
            "-s",
            "class",
            r#"'HTTP: path#read/write (user'"'"'s)'"#,
            "-s",
            "testType",
            "function",
            "-s",
            "size",
            "small",
            "-s",
            "level",
            "0",
            "-s",
            "stress",
            "3",
            "-s",
            "random",
            "true",
            "-s",
            "timeout",
            "7100",
            "-s",
            "snapshotWhenFail",
            "true",
            "-w",
            "7100",
        ]
    );
    req.options.stress = Some(0);
    assert!(plan(&req, &suites).is_err());
    req.options.stress = None;
    req.options.level = Some("0 -s random true".into());
    assert!(plan(&req, &suites).is_err());
    req.options.level = None;
    fs::write(&manifest, "{module:{testRunner:'ignored; bad'}}").unwrap();
    assert!(plan(&req, &suites).is_err());
    let mut id = suites[0].id(None);
    for name in [
        "bad,other",
        "x#case",
        "a\nb",
        "&b",
        "$(other)",
        "bad\\name",
        "bad\"name",
    ] {
        id.case = Some(name.into());
        assert!(scope(&id).is_err(), "{name}");
    }
}

#[test]
fn prefix_matching_keeps_explicit_siblings_and_parenthesized_titles_distinct() {
    let (_dir, mut req) = fixture();
    let file = req.project.modules[0].root.join("src/test/Params.test.ts");
    fs::write(
        &file,
        r#"describe('outer',()=>{describe("inner",()=>{
        it("row", 0, ()=>{});
        it("row_1", 0, ()=>{});
        it("value (kg)", 0, ()=>{});
    });});"#,
    )
    .unwrap();
    let tests = discover::discover(&req.project).unwrap();
    let inner = tests.iter().find(|s| s.name == "inner").unwrap();
    let mut id = inner.id(Some(&inner.cases[0]));
    id.case = Some("row_3".into());
    req.targets = vec![id];
    let plans = plan(&req, &tests).unwrap();
    let plan = &plans[0];
    assert_eq!(plan.filter.as_deref(), Some("outer#,outer.inner#row"));
    let mut parser = output::Parser::new(&req.project.root, "entry", TestKind::LocalTest);
    for (label, expected) in [
        ("inner#row_1", false),
        ("inner#row_10", true),
        ("inner#row_", false),
        ("outer.inner#row[0]", true),
        ("inner#row(3)", true),
        ("inner#row_2_other", false),
        ("other#row", false),
    ] {
        let mut result = parser.line(&format!("[PASS] {label} (4 ms)")).unwrap();
        assert_eq!(plan.selection.correlate(&mut result), expected, "{label}");
        if expected {
            assert_eq!(result.id.suite, "outer.inner");
            assert_eq!(result.location, Some((inner.file.clone(), 2, 1)));
            assert_eq!(result.duration_ms, Some(4));
        }
    }
    let result = parser.line("[PASS] inner#value (kg)").unwrap();
    assert_eq!(result.id.case.as_deref(), Some("value (kg)"));
    assert!(result.duration_ms.is_none());
    parser.module_root = &req.project.modules[0].root;
    let result=parser.junit("<testsuite name='outer.inner'><testcase name='row' file='src/test/Params.test.ts' line='2'/></testsuite>").unwrap();
    assert_eq!(result[0].location, Some((inner.file.clone(), 2, 1)));
}

#[cfg(unix)]
#[test]
fn filtered_local_nested_rows_are_checked_against_actual_reports() {
    let (_dir, mut req) = fixture();
    fs::write(
        req.project.modules[0].root.join("src/test/Local.spec.ets"),
        r#"
        describe("basket",()=>{describe("items",()=>{
            it("price",Level.LEVEL1,()=>{});
            it("status",Level.LEVEL2,()=>{});
        });});
    "#,
    )
    .unwrap();
    req.options.level = Some("1".into());
    req.group = Some(("entry".into(), TestKind::LocalTest));
    req.toolchain.hvigorw_path = Some(script(
        &req.project.root,
        "local-filter",
        r#"
case "$*" in *"scope=basket#,basket.items#price"*) ;; *) exit 1;; esac
echo "[PASS] items#price_0 (7 ms)"
echo "[FAIL] items#price_1 (4 ms)"
"#,
    ));
    let runner = HypiumRunner::new(Arc::new(Host), Arc::new(Host), Arc::new(Host));
    let report = runner
        .run(&req, &AtomicBool::new(false), &mut |_| {})
        .unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.results.len(), 2);
    assert_eq!(report.results[0].id.suite, "basket.items");
    assert_eq!(report.results[1].id.case.as_deref(), Some("price_1"));
    assert_eq!(report.results[1].status, TestStatus::Failed);
    req.targets = vec![report.results[1].id.clone()];
    req.toolchain.hvigorw_path = Some(script(
        &req.project.root,
        "wrong-filter",
        "echo '[PASS] items#status'",
    ));
    let report = runner
        .run(&req, &AtomicBool::new(false), &mut |_| {})
        .unwrap();
    assert!(report.results.is_empty());
    assert!(report.errors.iter().any(|e| e.contains("did not honor")));
}

#[test]
fn stress_attempts_cannot_replace_a_failure_with_a_later_pass() {
    let (_dir, mut req) = fixture();
    req.options.stress = Some(2);
    let mut run = Run {
        device: &Host,
        req: &req,
        cancel: &AtomicBool::new(false),
        emit: &mut |_| {},
        report: TestRunReport::default(),
    };
    let mut parser = output::Parser::new(&req.project.root, "entry", TestKind::OhosInstrumentTest);
    for line in [
        "[RUN] UI#adds",
        "[FAIL] UI#adds (8 ms)",
        "[RUN] UI#adds",
        "[PASS] UI#adds (2 ms)",
    ] {
        run.publish(parser.line(line).unwrap());
    }
    assert_eq!(run.report.results.len(), 1);
    assert_eq!(run.report.results[0].status, TestStatus::Failed);
    assert_eq!(run.report.results[0].duration_ms, Some(8));
}

#[cfg(unix)]
#[test]
fn target_and_shared_dependencies_are_fresh_before_test_install() {
    let (_dir, runner, mut req) = coverage_fixture();
    let root = &req.project.root;
    let shared = root.join("shared");
    fs::create_dir(&shared).unwrap();
    let entry = &req.project.modules[0];
    fs::write(
        entry.root.join("oh-package.json5"),
        "{dependencies:{common:'file:../../shared'}}",
    )
    .unwrap();
    fs::write(
        shared.join("oh-package.json5"),
        "{dependencies:{cycle:'file:../features/app'}}",
    )
    .unwrap();
    let m = ModuleInfo {
        name: "shared".into(),
        kind: ModuleKind::Hsp,
        root: shared.clone(),
        ..entry.clone()
    };
    req.project.modules.push(m);
    let report = runner.run(&req, &false.into(), &mut |_| {}).unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let marker = shared.join("build/demo/outputs/default/shared-signed.installed");
    assert!(marker.is_file());
    fs::remove_file(&marker).unwrap();
    req.toolchain.hvigorw_path = Some(script(
        root,
        "stale",
        r#"
case "$*" in
  *"module=entry@default"*) echo app >features/app/build/demo/outputs/default/entry-signed.hap;;
  *"module=shared@default"*) exit 0;;
  *) exit 42;;
esac"#,
    ));
    let report = runner.run(&req, &false.into(), &mut |_| {}).unwrap();
    assert!(
        report
            .errors
            .iter()
            .any(|e| e.contains("freshly packaged shared")),
        "{:?}",
        report.errors
    );
    assert!(!marker.exists());
}

#[cfg(unix)]
#[test]
fn capture_is_opt_in_and_limited_to_the_failing_case() {
    let (_dir, runner, mut req) = coverage_fixture();
    req.coverage = false;
    req.options.only_test_package = true;
    req.toolchain.hvigorw_path = Some(script(
        &req.project.root,
        "no-coverage",
        r#"
case "$*" in
  *coverage=true*) exit 1;;
  *"module=entry@ohosTest"*"assembleHap"*) ;;
  *) exit 1;;
esac
d=features/app/build/demo/outputs/ohosTest
mkdir -p "$d"
echo test > "$d/ui-signed.hap""#,
    ));
    req.toolchain.hdc_path = Some(script(
        &req.project.root,
        "failed",
        r#"echo "[FAIL] UI#adds (8 ms)""#,
    ));
    for enabled in [false, true] {
        req.options.capture_failures = enabled;
        let report = runner.run(&req, &false.into(), &mut |_| {}).unwrap();
        assert_eq!(
            report.evidence.len(),
            usize::from(enabled),
            "{:?}",
            report.errors
        );
        if let Some(e) = report.evidence.first() {
            assert_eq!(e.cases, req.targets);
            assert_eq!(e.screen.as_ref().unwrap().width, 1);
            assert_eq!(e.layout[0].text, "Hello");
        }
    }
}

#[test]
fn same_named_suites_across_files_keep_distinct_ids_results_exports_and_detect_ambiguous_filters() {
    let (_dir, mut req) = fixture();
    let local_dir = req.project.modules[0].root.join("src/test");
    fs::write(
        local_dir.join("A.test.ets"),
        "describe('SameSuite', () => {\n  it('shared', 0, () => {});\n  it('onlyA', 0, () => {});\n});\n",
    )
    .unwrap();
    fs::write(
        local_dir.join("B.test.ets"),
        "describe('SameSuite', () => {\n  it('shared', 0, () => {});\n  it('onlyB', 0, () => {});\n});\n",
    )
    .unwrap();

    let suites = discover::discover(&req.project).unwrap();
    let a = suites
        .iter()
        .find(|s| s.file.ends_with("A.test.ets"))
        .unwrap();
    let b = suites
        .iter()
        .find(|s| s.file.ends_with("B.test.ets"))
        .unwrap();
    let a_shared = a.id(Some(&a.cases[0]));
    let b_shared = b.id(Some(&b.cases[0]));
    let b_only = b.id(Some(&b.cases[1]));
    assert_ne!(a.id(None), b.id(None));
    assert_ne!(a_shared, b_shared);
    assert_eq!(
        TestSuite::resolve_id(&suites, &b_shared).unwrap().0.file,
        b.file
    );

    // Ambiguous suite/case filters reject running B when A shares the same Hypium scope.
    req.targets = vec![b.id(None)];
    assert!(plan(&req, &suites).is_err());
    req.targets = vec![b_shared.clone()];
    assert!(plan(&req, &suites).is_err());

    // A unique case inside a duplicated suite name can still target B cleanly.
    req.targets = vec![b_only.clone()];
    let unique_plans = plan(&req, &suites).unwrap();
    assert_eq!(unique_plans.len(), 1);
    assert_eq!(unique_plans[0].filter.as_deref(), Some("SameSuite#onlyB"));

    // Selecting both A and B coalesces into one plan covering both files without overwriting IDs.
    req.targets = vec![a_shared.clone(), b_shared.clone()];
    let both_plans = plan(&req, &suites).unwrap();
    assert_eq!(both_plans.len(), 1);

    // Located JUnit / stack results resolve to their own files and export without colliding.
    let xml = format!(
        r#"<testsuite name="SameSuite">
            <testcase classname="SameSuite" name="shared" file="{}" line="2" time="0.010"/>
            <testcase classname="SameSuite" name="shared" file="{}" line="2" time="0.020"><failure message="boom"/></testcase>
        </testsuite>"#,
        a.file.display(),
        b.file.display()
    );
    let mut parser = output::Parser::new(&req.project.root, "entry", TestKind::LocalTest);
    let mut parsed = parser.junit(&xml).unwrap();
    assert_eq!(parsed.len(), 2);
    assert!(both_plans[0].selection.correlate(&mut parsed[0]));
    assert!(both_plans[0].selection.correlate(&mut parsed[1]));
    assert_eq!(parsed[0].id, a_shared);
    assert_eq!(parsed[1].id, b_shared);
    assert_eq!(parsed[0].status, TestStatus::Passed);
    assert_eq!(parsed[1].status, TestStatus::Failed);

    let xml_report = fs::read_to_string(
        export::write(
            &req.project,
            &parsed,
            open_deveco_core::TestReportFormat::JunitXml,
        )
        .unwrap(),
    )
    .unwrap();
    let doc = roxmltree::Document::parse(&xml_report).unwrap();
    let exported_files = doc
        .descendants()
        .filter(|n| n.has_tag_name("testcase"))
        .filter_map(|n| n.attribute("file"))
        .collect::<Vec<_>>();
    assert_eq!(exported_files.len(), 2);
    assert!(exported_files.iter().any(|f| f.ends_with("A.test.ets")));
    assert!(exported_files.iter().any(|f| f.ends_with("B.test.ets")));

    let html_report = fs::read_to_string(
        export::write(
            &req.project,
            &parsed,
            open_deveco_core::TestReportFormat::Html,
        )
        .unwrap(),
    )
    .unwrap();
    assert!(html_report.contains("A.test.ets"));
    assert!(html_report.contains("B.test.ets"));
}
