//! Hypium test discovery and execution, independent of the desktop and plugin runners.
mod coverage;
mod debug;
mod discover;
mod export;
mod generate;
mod instrument;
mod output;
mod process;
mod reports;
#[cfg(test)]
mod tests;

use open_deveco_core::{
    BuildService, CoreError, CoreResult, DeviceService, ModuleInfo, ProjectInfo, TestEvent, TestId,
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

fn scope(id: &TestId) -> CoreResult<String> {
    for text in std::iter::once(&id.suite).chain(id.case.iter()) {
        if text.trim().is_empty() || text.contains(['#', ',']) || text.chars().any(char::is_control)
        {
            return Err(invalid("Invalid Hypium scope"));
        }
        if (id.kind == TestKind::OhosInstrumentTest || cfg!(windows))
            && !text
                .chars()
                .all(|c| c.is_alphanumeric() || "._- ".contains(c))
        {
            return Err(invalid("Unsupported character in test filter"));
        }
    }
    Ok(match &id.case {
        Some(case) => format!("{}#{case}", id.suite),
        None => id.suite.clone(),
    })
}

struct Plan<'a> {
    module: &'a ModuleInfo,
    kind: TestKind,
    filter: Option<String>,
}

fn plan<'a>(req: &'a TestRunRequest, suites: &[TestSuite]) -> CoreResult<Vec<Plan<'a>>> {
    identifier(&req.product)?;
    if req.debug.is_some() && (req.targets.len() != 1 || req.coverage) {
        return Err(invalid("Select one suite or case to debug"));
    }
    let mut plans = vec![];
    let mut seen = BTreeSet::new();
    for suite in suites {
        // Toolbar coverage has always run local tests. Installing a test HAP
        // requires a deliberate device group, suite, or case selection.
        if req.coverage
            && req.group.is_none()
            && req.targets.is_empty()
            && suite.kind != TestKind::LocalTest
        {
            continue;
        }
        if req
            .group
            .as_ref()
            .is_some_and(|(module, kind)| *module != suite.module || *kind != suite.kind)
        {
            continue;
        }
        let module = req
            .project
            .modules
            .iter()
            .find(|m| m.name == suite.module)
            .ok_or_else(|| invalid("Unknown test module"))?;
        identifier(&module.name)?;
        if req.targets.is_empty() {
            if seen.insert((&suite.module, suite.kind, None)) {
                plans.push(Plan {
                    module,
                    kind: suite.kind,
                    filter: None,
                });
            }
        } else {
            for target in &req.targets {
                if target.module != suite.module
                    || target.kind != suite.kind
                    || target.suite != suite.name
                {
                    continue;
                }
                if target
                    .case
                    .as_ref()
                    .is_some_and(|name| !suite.cases.iter().any(|case| case.name == *name))
                {
                    continue;
                }
                let filter = Some(scope(target)?);
                if seen.insert((&suite.module, suite.kind, filter.clone())) {
                    plans.push(Plan {
                        module,
                        kind: suite.kind,
                        filter,
                    });
                }
            }
        }
    }
    if plans.is_empty()
        || (!req.targets.is_empty()
            && plans.len() != req.targets.iter().collect::<BTreeSet<_>>().len())
    {
        return Err(invalid("Test not found. Refresh the test tree"));
    }
    Ok(plans)
}

struct Run<'a> {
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
        let mut accept = |run: &mut Self, item: TestResult| {
            if item.status == TestStatus::Running {
                running.insert(item.id.clone());
            } else {
                running.remove(&item.id);
                found.insert(item.id.clone());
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
        if found.is_empty() {
            return Err(failure("No completed Hypium tests in the current run"));
        }
        if let Some(filter) = &plan.filter
            && found
                .iter()
                .any(|id| &id.suite != filter && scope(id).as_ref() != Ok(filter))
        {
            return Err(failure("Test runner did not honor the requested selection"));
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
            .find(|target| target.name != "ohosTest" && target.applies_to(&req.product))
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
            "OpenHarmonyTestRunner",
        ]
        .map(String::from)
        .to_vec();
        if let Some(filter) = &plan.filter {
            let filter = if filter.contains(' ') {
                format!("'{filter}'")
            } else {
                filter.clone()
            };
            args.extend(["-s".into(), "class".into(), filter]);
        }
        args.extend(["-w".into(), "300000".into()]);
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
        let mut args = build_args(req, plan)?;
        args.extend(["assembleHap".into(), "--no-incremental".into()]);
        if req.coverage {
            args.extend([
                "-p".into(),
                "ohos-test-coverage=true".into(),
                "-p".into(),
                "coverage=true".into(),
            ]);
            if let Some(path) = instrument::Filter::read(&root, plan.module)?.path {
                args.extend([
                    "-p".into(),
                    format!("coverage-path-filter={}", path.display()),
                ]);
            }
        }
        let started = SystemTime::now();
        let mut local_sign = false;
        let status = process::run(req, &process::hvigor(req), &args, run.cancel, |line| {
            // Hvigor cannot decode the host vault's credential references. Only
            // delegate this specific signing error after packaging succeeded.
            const PASSWORD_LENGTH: &str = concat!(
                "Error Message: The length of the storePassword or keyPassword ",
                "field in the signature configuration is less than 32."
            );
            local_sign |= line.starts_with(PASSWORD_LENGTH);
            run.log(line);
        })?;
        if !status.success() && !local_sign {
            return Err(failure(format!("Failed to build ohosTest: {status}")));
        }
        let output = dir.join("outputs/ohosTest");
        let mut packages = vec![];
        for entry in fs::read_dir(&output).map_err(failure)? {
            let path = entry.map_err(failure)?.path();
            if path.extension().is_some_and(|e| e == "hap") && fresh(&path, &root, started) {
                packages.push(path);
            }
        }
        let signed: Vec<_> = packages
            .iter()
            .filter(|p| p.to_string_lossy().ends_with("-signed.hap"))
            .collect();
        if run.cancel.load(Ordering::Acquire) {
            return Err(failure("Test cancelled"));
        }
        let package = match signed.as_slice() {
            [path] if status.success() => (*path).clone(),
            [] if packages.len() == 1
                && packages[0].to_string_lossy().ends_with("-unsigned.hap") =>
            {
                let artifact = self.build.sign_hap(&root, &req.product, &packages[0])?;
                if !artifact.signed {
                    return Err(failure("Unsigned ohosTest HAP"));
                }
                artifact.output_path
            }
            _ => return Err(failure("Expected a freshly packaged ohosTest HAP")),
        };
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
        self.device.install_package(&device, &package)?;
        Ok(Instrument {
            device,
            bundle,
            module,
        })
    }
}

impl TestService for HypiumRunner {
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
                            }
                            run.execute(&plan, &hdc, &args, session).and_then(|()| {
                                if req.coverage {
                                    instrument::collect(&mut run, &plan, app, &hdc)?;
                                }
                                Ok(())
                            })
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
