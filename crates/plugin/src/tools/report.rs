//! Decode user-selected native output or a typed guest result before it reaches the UI.
use crate::api::{ChangeKind, TestRequest, TestStatus, ToolReport, VcsChange};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Format {
    #[default]
    Text,
    Json,
    GitStatus,
    Lcov,
}

#[derive(Debug)]
pub enum Output {
    Text(String),
    Report(ToolReport),
}

const MAX_ROWS: usize = 4096;

pub(super) fn path_ok(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !path.chars().any(char::is_control)
        && !path.contains([':', '\\'])
        && path.split('/').all(|p| !matches!(p, "" | "." | ".."))
}

pub(super) fn valid_case(suite: &str, name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 512
        && suite.len() <= 512
        && !name.chars().chain(suite.chars()).any(char::is_control)
}

pub fn validate_operation(enabled: bool, operation: &TestRequest) -> Result<(), String> {
    validate_selection(enabled, false, operation)
}

pub fn validate_selection(
    enabled: bool,
    coverage: bool,
    operation: &TestRequest,
) -> Result<(), String> {
    match operation {
        TestRequest::Run => Ok(()),
        TestRequest::Coverage if coverage => Ok(()),
        TestRequest::Discover if enabled => Ok(()),
        TestRequest::RunCase { suite, name } if enabled && valid_case(suite, name) => Ok(()),
        _ => Err("Unsupported or invalid test selection".into()),
    }
}

/// A discovery or single-case rerun cannot replace the report with coverage.
pub fn validate_result(
    cases: bool,
    operation: &TestRequest,
    report: &ToolReport,
) -> Result<(), String> {
    if matches!(report, ToolReport::Coverage { .. }) != (*operation == TestRequest::Coverage) {
        return Err("Expected a matching coverage request and report".into());
    }
    if cases && *operation != TestRequest::Coverage {
        validate_cases(operation, report)?;
    }
    Ok(())
}

/// Check identity as well as shape before merging a partial run with old results.
pub fn validate_cases(operation: &TestRequest, report: &ToolReport) -> Result<(), String> {
    let ToolReport::Tests { cases } = report else {
        return Err("Expected test report".into());
    };
    let mut seen = std::collections::BTreeSet::new();
    let valid = cases.iter().all(|case| {
        seen.insert((&case.suite, &case.name))
            && (case.status == TestStatus::Discovered) == (*operation == TestRequest::Discover)
    });
    if !valid
        || matches!(operation, TestRequest::RunCase { suite, name }
        if cases.len() != 1 || &cases[0].suite != suite || &cases[0].name != name)
    {
        return Err("Unexpected, missing or duplicate test case".into());
    }
    Ok(())
}

pub fn validate_report(point: &str, mut report: ToolReport) -> Result<ToolReport, String> {
    let valid = match (&mut report, point) {
        (ToolReport::Coverage { files }, "test.runner") => {
            super::coverage::normalize(files)?;
            true
        }
        (ToolReport::Tests { cases }, "test.runner") => {
            cases.len() <= MAX_ROWS
                && cases.iter().all(|case| {
                    valid_case(&case.suite, &case.name)
                        && case.message.len() <= 16384
                        && case.file.as_deref().is_none_or(path_ok)
                        && case.line.is_none_or(|line| line > 0 && case.file.is_some())
                })
        }
        (ToolReport::Changes { changes }, "vcs.action") => {
            changes.len() <= MAX_ROWS
                && changes.iter().all(|item| {
                    path_ok(&item.path)
                        && item.previous.as_deref().is_none_or(path_ok)
                        && item.message.len() <= 16384
                })
        }
        _ => false,
    };
    valid
        .then_some(report)
        .ok_or_else(|| "Invalid or mismatched tool report".to_owned())
}

impl Format {
    pub(super) fn accepts(self, point: &str) -> bool {
        match self {
            Self::Text => true,
            Self::Json => matches!(point, "test.runner" | "vcs.action"),
            Self::GitStatus => point == "vcs.action",
            Self::Lcov => point == "test.runner",
        }
    }

    pub(super) fn decode(
        self,
        point: &str,
        workspace: &std::path::Path,
        text: String,
        errors: String,
        status: std::process::ExitStatus,
    ) -> Result<Output, String> {
        if self == Self::Text {
            let result = format!("{text}\n{errors}").trim().to_owned();
            return if status.success() {
                Ok(Output::Text(result))
            } else {
                Err(format!("{status}\n{result}"))
            };
        }
        let report = match self {
            Self::Json => {
                serde_json::from_str(&text).map_err(|e| format!("{status}: {e}\n{errors}"))?
            }
            Self::GitStatus => git_status(&text)?,
            Self::Lcov => super::coverage::parse(&text, workspace)?,
            Self::Text => unreachable!(),
        };
        let report = validate_report(point, report)?;
        // Test runners conventionally exit nonzero when any case fails. Keep the
        // failure tree, but never turn a crashed runner into a successful run.
        let failed_cases = matches!(&report, ToolReport::Tests { cases } if cases.iter().any(|c| c.status == TestStatus::Failed));
        if !status.success() && !(failed_cases && status.code().is_some()) {
            return Err(format!("{status}\n{errors}"));
        }
        Ok(Output::Report(report))
    }
}

/// Git porcelain v1 -z writes the destination first and terminates each
/// path with NUL. A single file can have both staged and unstaged changes.
fn git_status(text: &str) -> Result<ToolReport, String> {
    let mut changes = Vec::new();
    if !text.is_empty() && !text.ends_with('\0') {
        return Err("Expected git status --porcelain=v1 -z".into());
    }
    let mut records = text.split_terminator('\0');
    while let Some(record) = records.next() {
        let (xy, path) = record.split_at_checked(3).ok_or("Invalid Git status")?;
        let [x, y, b' '] = *xy.as_bytes() else {
            return Err("Invalid Git status".into());
        };
        if !path_ok(path) || changes.len() >= MAX_ROWS {
            return Err("Invalid or oversized Git change list".into());
        }
        let conflict = x == b'U' || y == b'U' || matches!((x, y), (b'A', b'A') | (b'D', b'D'));
        let mut add = |status, staged, previous| {
            changes.push(VcsChange {
                path: path.to_owned(),
                status,
                previous,
                staged,
                message: String::new(),
            })
        };
        if conflict {
            add(ChangeKind::Conflicted, false, None);
            continue;
        }
        if xy == "?? " {
            add(ChangeKind::Untracked, false, None);
            continue;
        }
        if xy == "!! " {
            continue;
        }
        for (flag, staged) in [(x, true), (y, false)] {
            let (kind, old) = match flag {
                b' ' => continue,
                b'A' => (ChangeKind::Added, None),
                b'D' => (ChangeKind::Deleted, None),
                b'M' | b'T' => (ChangeKind::Modified, None),
                b'R' | b'C' => (
                    if flag == b'R' {
                        ChangeKind::Renamed
                    } else {
                        ChangeKind::Copied
                    },
                    Some(records.next().ok_or("Missing original path")?.to_string()),
                ),
                _ => return Err("Unknown Git status".into()),
            };
            add(kind, staged, old);
        }
    }
    Ok(ToolReport::Changes { changes })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_discovery_result_must_be_unique_and_unexecuted() {
        let row = serde_json::json!({"suite":"form","name":"save","status":"discovered"});
        let report = |n: usize| {
            serde_json::from_value(serde_json::json!({"kind":"tests","cases":vec![row.clone();n]}))
                .unwrap()
        };
        assert!(validate_cases(&TestRequest::Discover, &report(1)).is_ok());
        assert!(validate_cases(&TestRequest::Run, &report(1)).is_err());
        assert!(validate_cases(&TestRequest::Discover, &report(2)).is_err());
        assert!(
            validate_cases(
                &TestRequest::RunCase {
                    suite: "form".into(),
                    name: "save".into()
                },
                &report(0)
            )
            .is_err()
        );
    }

    #[test]
    fn porcelain_keeps_both_sides_of_a_rename_and_spaces() {
        let report = git_status("RM new name.rs\0old.rs\0?? test.rs\0UU conflict.rs\0").unwrap();
        let ToolReport::Changes { changes } = validate_report("vcs.action", report).unwrap() else {
            panic!()
        };
        assert_eq!(changes.len(), 4);
        assert_eq!(changes[0].previous.as_deref(), Some("old.rs"));
        assert!(changes[0].staged);
        assert!(!changes[1].staged);
        assert_eq!(changes[3].status, ChangeKind::Conflicted);
    }
    #[test]
    fn rejects_bad_report_paths_and_truncated_output() {
        for path in ["/a", "C:/a", "..", "a/../b", "a\\b", ""] {
            assert!(!path_ok(path));
        }
        assert!(git_status(" M truncated").is_err());
        assert!(git_status("R  file\0").is_err());
        assert!(validate_report("test.runner", git_status("?? file\0").unwrap()).is_err());
    }
}
