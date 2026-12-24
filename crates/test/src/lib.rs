//! Hypium test discovery and execution, independent of the desktop and plugin runners.
mod cloud_test;
mod coverage;
mod debug;
mod deploy;
mod discover;
mod export;
mod generate;
mod instrument;
mod output;
mod process;
mod reports;
mod selection;
use selection::plan;
#[cfg(test)]
use selection::scope;
#[cfg(test)]
mod tests;

use open_deveco_core::{
    BuildService, CoreError, CoreResult, DeviceService, ModuleInfo, ProjectInfo, TestEvent,
    TestKind, TestResult, TestRunReport, TestRunRequest, TestService, TestStatus, TestSuite,
};
use std::{
    collections::BTreeSet,
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::SystemTime,
};

fn failure(e: impl ToString) -> CoreError {
    CoreError::ProcessFailed(e.to_string())
}
fn invalid(e: impl ToString) -> CoreError {
    CoreError::InvalidInput(e.to_string())
}

pub struct HypiumRunner {
    build: Arc<dyn BuildService>,
    device: Arc<dyn DeviceService>,
    dap: Arc<dyn open_deveco_core::DapService>,
}

impl HypiumRunner {
    pub fn new(
        build: Arc<dyn BuildService>,
        device: Arc<dyn DeviceService>,
        dap: Arc<dyn open_deveco_core::DapService>,
    ) -> Self {
        Self { build, device, dap }
    }
}

fn identifier(value: &str) -> CoreResult<&str> {
    if value.is_empty()
        || value.starts_with(['-', '.'])
        || !value
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'))
    {
        Err(invalid(format!("Invalid test target: {value}")))
    } else {
        Ok(value)
    }
}

struct Plan<'a> {
    module: &'a ModuleInfo,
    kind: TestKind,
    filter: Option<String>,
    selection: selection::Selection<'a>,
}

struct Run<'a> {
    device: &'a dyn DeviceService,
    req: &'a TestRunRequest,
    cancel: &'a AtomicBool,
    emit: &'a mut dyn FnMut(TestEvent),
    report: TestRunReport,
}

impl Run<'_> {
    fn log(&mut self, line: String) {
        let lower = line.to_ascii_lowercase();
        if ["password", "passwd", "token=", "secret="]
            .iter()
            .any(|key| lower.contains(key))
        {
            (self.emit)(TestEvent::Output("[redacted]".into()));
        } else {
            (self.emit)(TestEvent::Output(line));
        }
    }

    fn publish(&mut self, mut item: TestResult) {
        if let Some(old) = self.report.results.iter_mut().find(|r| r.id == item.id) {
            // Repeated stress runs share a Hypium ID. A later successful
            // iteration must never mask a previous assertion failure.
            if self.req.options.stress.is_some_and(|n| n > 1)
                && old.status == TestStatus::Failed
                && item.status != TestStatus::Failed
            {
                return;
            }
            // The final source-mapped Hvigor report omits the per-case duration.
            if item.status == old.status {
                item.duration_ms = item.duration_ms.or(old.duration_ms);
            }
            *old = item.clone();
        } else {
            self.report.results.push(item.clone());
        }
        (self.emit)(TestEvent::Case(item));
    }

    fn execute(
        &mut self,
        plan: &Plan<'_>,
        program: &Path,
        args: &[String],
        mut session: Option<debug::Session<'_>>,
    ) -> CoreResult<()> {
        let root = self.req.project.root.canonicalize().map_err(failure)?;
        let mut parser = output::Parser::new(&root, &plan.module.name, plan.kind);
        parser.module_root = &plan.module.root;
        let started = SystemTime::now();
        let mut log = reports::LocalLog::default();
        let mut found = BTreeSet::new();
        let mut running = BTreeSet::new();
        let mut selection_mismatch = false;
        let mut accept = |run: &mut Self, mut item: TestResult| {
            if !plan.selection.correlate(&mut item) {
                selection_mismatch |= item.status != TestStatus::Skipped;
                return;
            }
            if item.status == TestStatus::Running {
                running.insert(item.id.clone());
            } else {
                running.remove(&item.id);
                found.insert(item.id.clone());
            }
            if item.status == TestStatus::Failed
                && item.id.kind == TestKind::OhosInstrumentTest
                && run.req.options.capture_failures
                && !run.cancel.load(Ordering::Acquire)
            {
                instrument::evidence(run, &item.id);
            }
            run.publish(item);
        };
        let result = process::stream(
            self.req,
            program,
            args,
            self.cancel,
            session.as_ref().and_then(|s| s.port),
            |event| {
                if let (Some(s), Some(config)) = (&mut session, &self.req.debug)
                    && s.ready(self.req, plan.module, started, &event)?
                {
                    let handle = s.attach(self.req, config, self.cancel)?;
                    (self.emit)(TestEvent::DebugStarted(handle));
                }
                match event {
                    process::Event::Spawned => {}
                    process::Event::Idle => {
                        if plan.kind == TestKind::LocalTest {
                            for row in log.read(self.req, plan.module, started, &mut parser)? {
                                accept(self, row);
                            }
                        }
                    }
                    process::Event::Line(line) => {
                        if let Some(row) = parser.line(&line) {
                            accept(self, row);
                        }
                        self.log(line);
                    }
                }
                Ok(())
            },
        );
        let missing_debug = session.as_ref().is_some_and(|s| !s.attached());
        if let Some(session) = session
            && let Err(e) = session.close()
        {
            self.report.errors.push(e.to_string());
        }
        let status = result?;
        if missing_debug {
            return Err(failure("The SDK test runner did not start the debugger"));
        }
        if plan.kind == TestKind::LocalTest {
            for row in log.read(self.req, plan.module, started, &mut parser)? {
                accept(self, row);
            }
            let mut reports = reports::read(self.req, plan.module, started, &mut parser)?;
            if self.req.coverage {
                instrument::Filter::read(&root, plan.module)?.apply(
                    self.req,
                    plan.module,
                    &mut reports.coverage,
                );
            }
            for item in reports.results {
                accept(self, item);
            }
            self.report.coverage.extend(reports.coverage);
        }
        if !status.success() {
            return Err(failure(format!(
                "{} exited with {status}",
                program.display()
            )));
        }
        if !running.is_empty() {
            return Err(failure("Test runner exited with unfinished tests"));
        }
        if selection_mismatch {
            return Err(failure("Test runner did not honor the requested selection"));
        }
        if found.is_empty() {
            return Err(failure("No completed Hypium tests in the current run"));
        }
        Ok(())
    }

    fn local(&mut self, plan: &Plan<'_>, runner: &HypiumRunner) -> CoreResult<()> {
        let mut args = build_args(self.req, plan)?;
        args.extend([
            "test".into(),
            "-p".into(),
            format!("coverage={}", self.req.coverage),
        ]);
        if let Some(scope) = &plan.filter {
            args.extend(["-p".into(), format!("scope={scope}")]);
        }
        let session = self
            .req
            .debug
            .as_ref()
            .map(|_| debug::Session::local(runner))
            .transpose()?;
        self.execute(plan, &process::hvigor(self.req), &args, session)
    }
}

fn build_args(req: &TestRunRequest, plan: &Plan<'_>) -> CoreResult<Vec<String>> {
    let module = plan.module;
    let target = match plan.kind {
        TestKind::OhosInstrumentTest => "ohosTest",
        TestKind::LocalTest => module
            .targets
            .iter()
            .find(|target| target.applies_to(&req.product))
            .map_or("default", |target| target.name.as_str()),
    };
    Ok(vec![
        "--mode".into(),
        "module".into(),
        "-p".into(),
        format!("module={}@{}", module.name, identifier(target)?),
        "-p".into(),
        format!("product={}", req.product),
        "--no-daemon".into(),
    ])
}

struct Instrument {
    build_started: SystemTime,
    device: String,
    bundle: String,
    module: String,
}

impl Instrument {
    fn args(&self, plan: &Plan<'_>) -> Vec<String> {
        let mut args = [
            "-t",
            &self.device,
            "shell",
            "aa",
            "test",
            "-b",
            &self.bundle,
            "-m",
            &self.module,
            "-s",
            "unittest",
            &plan.selection.runner,
        ]
        .map(String::from)
        .to_vec();
        plan.selection.append(&mut args);
        args
    }
}

fn fresh(path: &Path, root: &Path, started: SystemTime) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() > 0 && m.modified().is_ok_and(|t| t >= started))
        && path.canonicalize().is_ok_and(|p| p.starts_with(root))
}

impl HypiumRunner {
    fn install(&self, plan: &Plan<'_>, run: &mut Run<'_>) -> CoreResult<Instrument> {
        let req = run.req;
        let device = req
            .device_id
            .as_deref()
            .filter(|s| {
                !s.trim().is_empty() && !s.starts_with('-') && !s.chars().any(char::is_control)
            })
            .ok_or_else(|| invalid("Select a device to run instrument tests"))?
            .to_owned();
        let root = req.project.root.canonicalize().map_err(failure)?;
        let dir = plan.module.root.join("build").join(&req.product);
        let (packages, started) = deploy::packages(self, run, plan.module)?;
        let metadata = dir.join("intermediates/package/ohosTest/module.json");
        let source = if fresh(&metadata, &root, started) {
            metadata
        } else {
            plan.module.root.join("src/ohosTest/module.json5")
        };
        let manifest: serde_json::Value =
            json5::from_str(&fs::read_to_string(source).map_err(failure)?)
                .map_err(|_| invalid("Invalid ohosTest module manifest"))?;
        let bundle = identifier(
            manifest["app"]["bundleName"]
                .as_str()
                .or(req.project.bundle_name.as_deref())
                .unwrap_or_default(),
        )?
        .into();
        let module = identifier(
            manifest["module"]["name"]
                .as_str()
                .unwrap_or(&plan.module.name),
        )?
        .into();
        if run.cancel.load(Ordering::Acquire) {
            return Err(failure("Test cancelled"));
        }
        self.device.configure_toolchain(&req.toolchain);
        self.device
            .install_packages(&device, &packages, true, &[])?;
        Ok(Instrument {
            build_started: started,
            device,
            bundle,
            module,
        })
    }
}

impl TestService for HypiumRunner {
    fn create_ui_test(
        &self,
        project: &ProjectInfo,
        source: &Path,
        line: u32,
    ) -> CoreResult<std::path::PathBuf> {
        generate::create_ui(project, source, line)
    }
    fn export_coverage(
        &self,
        project: &ProjectInfo,
        files: &[open_deveco_core::FileCoverage],
        format: open_deveco_core::CoverageReportFormat,
    ) -> CoreResult<std::path::PathBuf> {
        export::coverage(project, files, format)
    }
    fn import_coverage(
        &self,
        project: &ProjectInfo,
        report: &Path,
    ) -> Result<
        open_deveco_core::plugin::CoverageImport,
        open_deveco_core::plugin::CoverageImportError,
    > {
        coverage::import(project, report)
    }
    fn create_test(
        &self,
        project: &ProjectInfo,
        source: &Path,
        line: u32,
        kind: TestKind,
        mock: bool,
    ) -> CoreResult<std::path::PathBuf> {
        generate::create(project, source, line, kind, mock)
    }
    fn export_report(
        &self,
        project: &ProjectInfo,
        results: &[TestResult],
        format: open_deveco_core::TestReportFormat,
    ) -> CoreResult<std::path::PathBuf> {
        export::write(project, results, format)
    }
    fn cloud_test_preflight(
        &self,
        project: &ProjectInfo,
        request: &open_deveco_core::CloudTestRequest,
        cancel: &AtomicBool,
    ) -> CoreResult<open_deveco_core::CloudTestPreflight> {
        cloud_test::preflight(self, project, request, cancel)
    }
    fn cloud_test_sign_in(&self, cancel: &AtomicBool) -> CoreResult<String> {
        cloud_test::sign_in(self, cancel)
    }
    fn cloud_test_start(
        &self,
        project: &ProjectInfo,
        request: &open_deveco_core::CloudTestRequest,
        confirmation: &open_deveco_core::CloudTestConfirmation,
        cancel: &AtomicBool,
    ) -> CoreResult<open_deveco_core::CloudTestTask> {
        cloud_test::start(self, project, request, confirmation, cancel)
    }
    fn cloud_test_status(
        &self,
        project: &ProjectInfo,
        task: &open_deveco_core::CloudTestTask,
        cancel: &AtomicBool,
    ) -> CoreResult<open_deveco_core::CloudTestTask> {
        cloud_test::status(self, project, task, cancel)
    }
    fn remote_real_device_state(
        &self,
        bundle: &str,
        cancel: &AtomicBool,
    ) -> CoreResult<open_deveco_core::CloudTestState> {
        cloud_test::remote_device_state(self, bundle, cancel)
    }
    fn remote_real_device_sign_in(&self, cancel: &AtomicBool) -> CoreResult<String> {
        cloud_test::sign_in(self, cancel)
    }
    fn name(&self) -> &'static str {
        "hypium(hvigor+hdc)"
    }
    fn discover(&self, project: &ProjectInfo) -> CoreResult<Vec<TestSuite>> {
        discover::discover(project)
    }

    fn run(
        &self,
        req: &TestRunRequest,
        cancel: &AtomicBool,
        emit: &mut dyn FnMut(TestEvent),
    ) -> CoreResult<TestRunReport> {
        let suites = self.discover(&req.project)?;
        let mut run = Run {
            device: self.device.as_ref(),
            req,
            cancel,
            emit,
            report: TestRunReport::default(),
        };
        let mut installed = std::collections::BTreeMap::new();
        for plan in plan(req, &suites)? {
            if cancel.load(Ordering::Acquire) {
                break;
            }
            for item in plan.selection.skipped() {
                run.publish(item);
            }
            if plan.selection.skipped_only() {
                continue;
            }
            let result = match plan.kind {
                TestKind::LocalTest => run.local(&plan, self),
                TestKind::OhosInstrumentTest => {
                    let target = installed
                        .entry(plan.module.name.clone())
                        .or_insert_with(|| self.install(&plan, &mut run));
                    match target {
                        Err(e) => Err(e.clone()),
                        Ok(app) => {
                            let hdc = self.device.hdc_executable(&req.toolchain)?;
                            let mut args = app.args(&plan);
                            let session = req.debug.as_ref().map(|_| {
                                args.push("-D".into());
                                debug::Session::new(self, app)
                            });
                            if req.coverage {
                                args.extend(["-s".into(), "coverage".into(), "true".into()]);
                                instrument::execute(&mut run, &plan, app, &hdc, &args)
                            } else {
                                run.execute(&plan, &hdc, &args, session)
                            }
                        }
                    }
                }
            };
            if let Err(err) = result
                && !cancel.load(Ordering::Acquire)
            {
                let message = format!("{}: {err}", plan.module.name);
                if !run.report.errors.contains(&message) {
                    run.log(message.clone());
                    run.report.errors.push(message);
                }
            }
        }
        run.report.cancelled = cancel.load(Ordering::Acquire);
        if req.coverage
            && !run.report.cancelled
            && run.report.errors.is_empty()
            && run.report.coverage.is_empty()
        {
            run.report
                .errors
                .push("No coverage report was produced for the current run".into());
        }
        coverage::merge(&mut run.report.coverage);
        Ok(run.report)
    }
}
