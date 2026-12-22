//! Built-in Hypium testing. All positions are one-based and relative to the workspace.
use super::{ProjectInfo, ToolchainSettings};
use std::path::PathBuf;

pub use crate::plugin::CoverageFile as FileCoverage;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum TestKind {
    LocalTest,
    OhosInstrumentTest,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TestCase {
    pub name: String,
    pub line: u32,
    /// Includes inherited xdescribe state.
    pub skipped: bool,
    /// Canonical Hypium CLI spellings such as function, small and 0.
    pub test_type: Option<String>,
    pub size: Option<String>,
    pub level: Option<String>,
}

impl TestCase {
    /// Parameter rows retain their own result IDs. A literal case with the
    /// reported name always takes precedence over a matching base case.
    pub fn matches_name(&self, reported: &str) -> bool {
        if reported == self.name {
            return true;
        }
        let Some(suffix) = reported.strip_prefix(&self.name) else {
            return false;
        };
        suffix
            .strip_prefix('_')
            .or_else(|| suffix.strip_prefix('[')?.strip_suffix(']'))
            .or_else(|| suffix.strip_prefix('(')?.strip_suffix(')'))
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TestSuite {
    pub module: String,
    pub kind: TestKind,
    pub file: PathBuf,
    pub name: String,
    pub line: u32,
    /// Names of enclosing describes, from the outermost to the immediate parent.
    pub parents: Vec<String>,
    pub skipped: bool,
    pub cases: Vec<TestCase>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct TestId {
    pub module: String,
    pub kind: TestKind,
    pub suite: String,
    /// None selects all tests in this suite.
    pub case: Option<String>,
}

impl TestSuite {
    /// The Hypium nesting filter uses a dot-separated path before the #case part.
    pub fn qualified_name(&self) -> String {
        if self.parents.is_empty() {
            self.name.clone()
        } else {
            format!("{}.{}", self.parents.join("."), self.name)
        }
    }

    pub fn id(&self, case: Option<&TestCase>) -> TestId {
        TestId {
            module: self.module.clone(),
            kind: self.kind,
            suite: self.qualified_name(),
            case: case.map(|c| c.name.clone()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TestStatus {
    Running,
    Passed,
    Failed,
    Skipped,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TestResult {
    pub id: TestId,
    pub status: TestStatus,
    pub duration_ms: Option<u64>,
    pub message: String,
    pub location: Option<(PathBuf, u32, u32)>,
}

/// Hypium runner arguments. Empty values preserve the project defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TestOptions {
    pub test_type: Option<String>,
    pub size: Option<String>,
    pub level: Option<String>,
    pub stress: Option<u32>,
    pub random: bool,
    pub timeout_ms: Option<u64>,
    /// Capture a failing instrument run on the selected device.
    pub capture_failures: bool,
    pub skip_dependencies: bool,
    pub only_test_package: bool,
}

#[derive(Clone, Debug)]
pub struct TestRunRequest {
    pub project: ProjectInfo,
    pub options: TestOptions,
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

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum TestEvent {
    Output(String),
    Case(TestResult),
    DebugStarted(super::DebugSessionHandle),
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct TestRunReport {
    pub results: Vec<TestResult>,
    pub evidence: Vec<TestEvidence>,
    pub coverage: Vec<FileCoverage>,
    pub errors: Vec<String>,
    pub cancelled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoverageReportFormat {
    Html,
    Lcov,
    Cobertura,
}

/// In-memory failure evidence, kept only with the active project's results.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TestEvidence {
    pub cases: Vec<TestId>,
    pub screen: Option<super::DeviceScreen>,
    pub layout: Vec<super::UiInspectorNode>,
}
