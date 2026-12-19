//! Built-in Hypium testing. All positions are one-based and relative to the workspace.
use super::{ProjectInfo, ToolchainSettings};
use std::path::PathBuf;

pub use crate::plugin::CoverageFile as FileCoverage;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TestKind {
    LocalTest,
    OhosInstrumentTest,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestCase {
    pub name: String,
    pub line: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestSuite {
    pub module: String,
    pub kind: TestKind,
    pub file: PathBuf,
    pub name: String,
    pub line: u32,
    pub cases: Vec<TestCase>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TestId {
    pub module: String,
    pub kind: TestKind,
    pub suite: String,
    /// None selects all tests in this suite.
    pub case: Option<String>,
}

impl TestSuite {
    pub fn id(&self, case: Option<&TestCase>) -> TestId {
        TestId {
            module: self.module.clone(),
            kind: self.kind,
            suite: self.name.clone(),
            case: case.map(|c| c.name.clone()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestStatus {
    Running,
    Passed,
    Failed,
    Skipped,
}

#[derive(Clone, Debug)]
pub struct TestResult {
    pub id: TestId,
    pub status: TestStatus,
    pub duration_ms: Option<u64>,
    pub message: String,
    pub location: Option<(PathBuf, u32, u32)>,
}

#[derive(Clone, Debug)]
pub struct TestRunRequest {
    pub project: ProjectInfo,
    pub product: String,
    pub toolchain: ToolchainSettings,
    pub device_id: Option<String>,
    /// Limit execution to a module and source set.
    pub group: Option<(String, TestKind)>,
    /// Empty runs all discovered suites in scope.
    pub targets: Vec<TestId>,
    /// Run selected local or device suites with instrumentation.
    pub coverage: bool,
    /// Initial breakpoint, watch and exception settings for a single suite or case.
    pub debug: Option<super::DebugSessionConfig>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestReportFormat {
    JunitXml,
    Html,
}

#[derive(Clone, Debug)]
pub enum TestEvent {
    Output(String),
    Case(TestResult),
    DebugStarted(super::DebugSessionHandle),
}

#[derive(Clone, Debug, Default)]
pub struct TestRunReport {
    pub results: Vec<TestResult>,
    pub coverage: Vec<FileCoverage>,
    pub errors: Vec<String>,
    pub cancelled: bool,
}
