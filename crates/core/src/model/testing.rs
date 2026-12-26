//! Built-in Hypium testing. All positions are one-based and relative to the workspace.
use super::{ProjectInfo, ToolchainSettings};
use std::path::PathBuf;

pub use crate::plugin::CoverageFile as FileCoverage;

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum TestKind {
    #[default]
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

#[derive(
    Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct TestId {
    pub module: String,
    pub kind: TestKind,
    /// Workspace-relative path of the file declaring the suite/case when known.
    #[serde(default)]
    pub file: PathBuf,
    pub suite: String,
    /// None selects all tests in this suite.
    pub case: Option<String>,
    /// One-based declaration line when known (suite line if `case` is None, else case line).
    #[serde(default)]
    pub line: Option<u32>,
}

impl TestId {
    /// Returns the Hypium filter string displayed in diagnostics and ambiguity warnings.
    pub fn filter_label(&self) -> String {
        match self.case.as_deref() {
            Some(case) => format!("{}#{case}", self.suite),
            None => self.suite.clone(),
        }
    }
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
            file: self.file.clone(),
            suite: self.qualified_name(),
            case: case.map(|c| c.name.clone()),
            line: Some(case.map_or(self.line, |c| c.line)),
        }
    }

    /// Returns whether this suite matches `id`'s module, kind, qualified suite name,
    /// and source file (when known on `id`).
    pub fn same_target_scope(&self, id: &TestId) -> bool {
        self.kind == id.kind
            && self.module == id.module
            && self.qualified_name() == id.suite
            && (id.file.as_os_str().is_empty() || self.file == id.file)
    }

    /// Returns the declared test case matching `id` inside `self`, preferring an exact
    /// declaration line and literal name before parameterized suffix matches.
    pub fn case_for_id(&self, id: &TestId) -> Option<&TestCase> {
        let name = id.case.as_deref()?;
        if let Some(line) = id.line
            && let Some(found) = self
                .cases
                .iter()
                .find(|c| c.line == line && c.name == name)
                .or_else(|| {
                    self.cases
                        .iter()
                        .find(|c| c.line == line && c.matches_name(name))
                })
        {
            return Some(found);
        }
        self.cases
            .iter()
            .find(|c| c.name == name)
            .or_else(|| self.cases.iter().find(|c| c.matches_name(name)))
    }

    /// Resolves `id` to its declaring suite (and optional case) without crossing files
    /// when `id.file` is specified.
    pub fn resolve_id<'a>(
        suites: &'a [TestSuite],
        id: &TestId,
    ) -> Option<(&'a TestSuite, Option<&'a TestCase>)> {
        let candidates = suites
            .iter()
            .filter(|s| s.same_target_scope(id))
            .collect::<Vec<_>>();
        if let Some(name) = id.case.as_deref() {
            if let Some(line) = id.line
                && let Some(&suite) = candidates.iter().find(|s| {
                    s.cases
                        .iter()
                        .any(|c| c.line == line && c.matches_name(name))
                })
            {
                return Some((suite, suite.case_for_id(id)));
            }
            for suite in &candidates {
                if let Some(case) = suite.case_for_id(id) {
                    return Some((suite, Some(case)));
                }
            }
            return None;
        }
        if let Some(line) = id.line
            && let Some(&suite) = candidates.iter().find(|s| s.line == line)
        {
            return Some((suite, None));
        }
        candidates.into_iter().next().map(|s| (s, None))
    }

    /// Returns whether `self` is a nested suite declared lexically inside `outer` in the same file.
    pub fn is_descendant_of(&self, outer: &TestSuite) -> bool {
        self.file == outer.file
            && self.line >= outer.line
            && self.parents.starts_with(&outer.parents)
            && self.parents.get(outer.parents.len()) == Some(&outer.name)
    }

    /// Returns all `(suite, optional case)` declarations sharing the same Hypium CLI filter
    /// as `target` within `suites` when more than one declaration exists.
    pub fn filter_conflicts<'a>(
        suites: &'a [TestSuite],
        target: &TestId,
    ) -> Vec<(&'a TestSuite, Option<&'a TestCase>)> {
        if target.suite.is_empty() {
            return Vec::new();
        }
        let mut matches = Vec::new();
        for suite in suites {
            if suite.module != target.module
                || suite.kind != target.kind
                || suite.qualified_name() != target.suite
            {
                continue;
            }
            if let Some(name) = target.case.as_deref() {
                let exact = suite.cases.iter().any(|c| c.name == name);
                for case in &suite.cases {
                    let case_matches = if exact {
                        case.name == name
                    } else {
                        case.matches_name(name)
                    };
                    if case_matches {
                        matches.push((suite, Some(case)));
                    }
                }
            } else {
                matches.push((suite, None));
            }
        }
        if matches.len() > 1 {
            matches
        } else {
            Vec::new()
        }
    }

    /// Returns conflicting declarations for `target` that are not already covered by
    /// `selected_targets`, or an empty list if all matching declarations were requested.
    pub fn uncovered_filter_conflicts<'a>(
        suites: &'a [TestSuite],
        target: &TestId,
        selected_targets: &[(&TestSuite, Option<&TestCase>)],
    ) -> Vec<(&'a TestSuite, Option<&'a TestCase>)> {
        let conflicts = Self::filter_conflicts(suites, target);
        let has_uncovered = conflicts.iter().any(|(other_suite, other_case)| {
            !selected_targets
                .iter()
                .any(|&(req_suite, req_case)| match req_case {
                    Some(rc) => {
                        std::ptr::eq(req_suite, *other_suite)
                            && other_case.is_some_and(|oc| std::ptr::eq(rc, oc))
                    }
                    None => {
                        std::ptr::eq(req_suite, *other_suite)
                            || other_suite.is_descendant_of(req_suite)
                    }
                })
        });
        if has_uncovered { conflicts } else { Vec::new() }
    }

    /// Formats unique sorted `file:line` labels for conflict lists returned by `filter_conflicts`.
    pub fn conflict_locations(conflicts: &[(&TestSuite, Option<&TestCase>)]) -> String {
        conflicts
            .iter()
            .map(|(suite, _)| format!("{}:{}", suite.file.display(), suite.line))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(", ")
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
