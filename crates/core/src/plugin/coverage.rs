//! Portable test coverage. Producers supply evidence, never percentages.
//! Lines are one-based and filenames use workspace-relative slash paths.
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageFile {
    pub path: String,
    #[serde(default)]
    pub lines: Vec<CoverageLine>,
    /// One aggregate per source line, including branches never evaluated.
    #[serde(default)]
    pub branches: Vec<CoverageBranch>,
    #[serde(default)]
    pub functions: Vec<CoverageFunction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageLine {
    pub line: u32,
    pub hits: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageBranch {
    pub line: u32,
    pub covered: u32,
    pub total: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageFunction {
    pub line: u32,
    pub name: String,
    pub hits: u64,
}

/// Result of reading a coverage report collected outside this IDE.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoverageImport {
    pub files: Vec<CoverageFile>,
    /// Report source paths that did not map to a file in the current project.
    pub unmapped: Vec<String>,
}

/// Why a coverage report could not be imported. Structured so hosts localize
/// the message without inspecting parser text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoverageImportError {
    UnsupportedFormat,
    EmptyReport,
    InvalidReport(String),
    Unreadable(String),
    NoMatchingSources,
    Unavailable,
}

impl fmt::Display for CoverageImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFormat => write!(f, "unsupported coverage report format"),
            Self::EmptyReport => write!(f, "coverage report contains no records"),
            Self::InvalidReport(detail) => write!(f, "invalid coverage report: {detail}"),
            Self::Unreadable(detail) => write!(f, "cannot read coverage report: {detail}"),
            Self::NoMatchingSources => write!(f, "no report paths match project sources"),
            Self::Unavailable => write!(f, "coverage import is unavailable"),
        }
    }
}

impl std::error::Error for CoverageImportError {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoverageCount {
    pub covered: u64,
    pub total: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoverageSummary {
    pub lines: CoverageCount,
    pub branches: CoverageCount,
    pub functions: CoverageCount,
}

impl CoverageSummary {
    /// Global rates use summed numerators and denominators, never mean file rates.
    pub fn of(files: &[CoverageFile]) -> Self {
        let mut result = Self::default();
        for file in files {
            result.lines.total += file.lines.len() as u64;
            result.lines.covered += file.lines.iter().filter(|l| l.hits > 0).count() as u64;
            for branch in &file.branches {
                result.branches.total += u64::from(branch.total);
                result.branches.covered += u64::from(branch.covered);
            }
            result.functions.total += file.functions.len() as u64;
            result.functions.covered += file.functions.iter().filter(|f| f.hits > 0).count() as u64;
        }
        result
    }
}

impl CoverageFile {
    pub fn summary(&self) -> CoverageSummary {
        CoverageSummary::of(std::slice::from_ref(self))
    }

    /// Prefer the first missed opportunity, falling back to the first valid location.
    pub fn target_line(&self) -> Option<u32> {
        let lines = self.lines.iter().map(|l| (l.line, l.hits == 0));
        let branches = self.branches.iter().map(|b| (b.line, b.covered < b.total));
        let functions = self.functions.iter().map(|f| (f.line, f.hits == 0));
        lines
            .chain(branches)
            .chain(functions)
            .min_by_key(|&(line, missed)| (!missed, line))
            .map(|(line, _)| line)
    }
}
