//! Portable, presentation-neutral results shared by the SDK and local runners.
use serde::{Deserialize, Serialize};

/// An opt-in test runner can enumerate cases without running them and
/// subsequently receive a stable (suite, name) from its own report.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum TestRequest {
    #[default]
    Run,
    Discover,
    Coverage,
    RunCase {
        suite: String,
        name: String,
    },
}

/// Only the user's local profile can associate a test with a debugger.
/// None of these fields are interpolated into DAP parameters.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestTarget {
    pub runner: String,
    pub suite: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum ToolReport {
    Tests { cases: Vec<TestCase> },
    Coverage { files: Vec<super::CoverageFile> },
    Changes { changes: Vec<VcsChange> },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TestCase {
    #[serde(default)]
    pub suite: String,
    pub name: String,
    pub status: TestStatus,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub message: String,
    /// Workspace-relative file. Line numbers are one-based.
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub line: Option<u32>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TestStatus {
    Discovered,
    Passed,
    Failed,
    Skipped,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VcsChange {
    pub path: String,
    pub status: ChangeKind,
    #[serde(default)]
    pub previous: Option<String>,
    #[serde(default)]
    pub staged: bool,
    #[serde(default)]
    pub message: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    Untracked,
    Conflicted,
    /// Matched by an ignore rule; kept for editor tab presentation.
    Ignored,
}
