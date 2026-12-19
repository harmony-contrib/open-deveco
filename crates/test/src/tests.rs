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
        assert_eq!(config.device_id, "usb1");
        assert_eq!(config.bundle_name, "org.demo");
        assert_eq!(config.pid, Some(431));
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
case "$*" in *"module=entry@ohosTest"*"assembleHap"*) ;; *) exit 1;; esac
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
