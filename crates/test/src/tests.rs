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
case "$*" in *"module=entry@ohosTest"*"assembleHap"*"ohos-test-coverage=true"*) ;; *) exit 1;; esac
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
