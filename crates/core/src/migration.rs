//! Guided project migration plan, previewable changes and summary reports.
use crate::{DiagnosticSeverity, ModuleInfo};
use std::{cmp::Ordering, path::PathBuf};

/// Hvigor/OHPM modelVersion values supported by the current toolchain.
pub const MODEL_VERSIONS: [&str; 14] = [
    "5.0.0", "5.0.1", "5.0.2", "5.0.3", "5.0.4", "5.0.5", "5.1.0", "5.1.1", "6.0.0", "6.0.1",
    "6.0.2", "6.1.0", "6.1.1", "26.0.0",
];

/// Trim and match a requested migration target against the supported toolchain versions.
pub fn supported_model_version(value: &str) -> Option<&'static str> {
    let value = value.trim();
    MODEL_VERSIONS
        .iter()
        .copied()
        .find(|version| *version == value)
}

/// Compare dot-separated numeric modelVersion values.
pub fn compare_model_versions(left: &str, right: &str) -> Ordering {
    let parts = |value: &str| {
        value
            .trim()
            .split('.')
            .map(|part| part.trim().parse::<u64>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    let (left, right) = (parts(left), parts(right));
    for index in 0..left.len().max(right.len()) {
        let ordering = left
            .get(index)
            .copied()
            .unwrap_or(0)
            .cmp(&right.get(index).copied().unwrap_or(0));
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    Ordering::Equal
}

/// Selectable modelVersion destinations, newest first, not older than any current value.
pub fn model_version_targets<'a>(current: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let floor = current
        .into_iter()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .max_by(|left, right| compare_model_versions(left, right));
    MODEL_VERSIONS
        .iter()
        .rev()
        .filter(|target| {
            floor.is_none_or(|floor| compare_model_versions(target, floor) != Ordering::Less)
        })
        .map(|target| (*target).to_owned())
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MigrationCategory {
    Api,
    Dependency,
    Configuration,
    Model,
    Permission,
}

impl MigrationCategory {
    pub const ALL: [Self; 5] = [
        Self::Api,
        Self::Dependency,
        Self::Configuration,
        Self::Model,
        Self::Permission,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Api => "api",
            Self::Dependency => "dependency",
            Self::Configuration => "configuration",
            Self::Model => "model",
            Self::Permission => "permission",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MigrationReportFormat {
    Markdown,
    Html,
}

/// One reviewable change with its full file before/after preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationChange {
    pub id: String,
    pub category: MigrationCategory,
    pub severity: DiagnosticSeverity,
    pub module: String,
    pub title: String,
    pub detail: String,
    pub file: PathBuf,
    pub line: u32,
    pub column: u32,
    pub before: String,
    pub after: String,
    pub symbol: String,
    pub code: Option<String>,
    /// Advisory findings need manual work and are never applied automatically.
    pub manual: bool,
}

impl MigrationChange {
    pub fn applicable(&self) -> bool {
        !self.manual && self.before != self.after
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationPlanRequest {
    pub root: PathBuf,
    pub product_name: String,
    pub modules: Vec<ModuleInfo>,
    pub from_api: u32,
    pub to_api: u32,
    pub memory_mb: u32,
    pub categories: Vec<MigrationCategory>,
    /// Destination modelVersion for both Hvigor and OHPM manifests. Empty keeps
    /// the legacy default target used by older callers.
    pub to_model_version: String,
}

/// Current project manifest modelVersion declarations and selectable destinations.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationModelVersions {
    /// Root `hvigor/hvigor-config.json5` (or legacy `hvigor-config.json5`) value.
    pub hvigor: Option<String>,
    /// Root `oh-package.json5` value.
    pub ohpm: Option<String>,
    /// Supported destinations, newest first, not older than the current values.
    pub targets: Vec<String>,
}

impl MigrationModelVersions {
    /// True when at least one manifest is older than the requested destination.
    pub fn needs_migration(&self, target: &str) -> bool {
        [self.hvigor.as_deref(), self.ohpm.as_deref()]
            .into_iter()
            .flatten()
            .any(|current| compare_model_versions(current, target) == Ordering::Less)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationPlan {
    pub files: usize,
    pub changes: Vec<MigrationChange>,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationApplyReport {
    pub applied: Vec<String>,
    pub files: Vec<PathBuf>,
}

impl MigrationPlan {
    pub fn render_report(&self, applied: &[String], format: MigrationReportFormat) -> String {
        let is_applied = |change: &MigrationChange| applied.iter().any(|id| id == &change.id);
        let applied_count = self.changes.iter().filter(|c| is_applied(c)).count();
        let manual = self.changes.iter().filter(|c| c.manual).count();
        let pending = self.changes.len().saturating_sub(applied_count + manual);
        let category_count = |category: MigrationCategory| {
            self.changes
                .iter()
                .filter(|c| c.category == category)
                .count()
        };
        let escape = |value: &str| {
            value
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        let severity = |value: DiagnosticSeverity| match value {
            DiagnosticSeverity::Error => "Error",
            DiagnosticSeverity::Warning => "Warning",
            DiagnosticSeverity::Information => "Information",
            DiagnosticSeverity::Hint => "Hint",
        };
        match format {
            MigrationReportFormat::Markdown => {
                let mut out = String::from("# Migration Summary\n\n");
                out.push_str(&format!(
                    "- Total changes: {}\n- Applied: {applied_count}\n- Pending: {pending}\n- Manual: {manual}\n\n",
                    self.changes.len()
                ));
                out.push_str("## By category\n\n| Category | Count |\n| --- | --- |\n");
                for category in MigrationCategory::ALL {
                    out.push_str(&format!(
                        "| {} | {} |\n",
                        category.id(),
                        category_count(category)
                    ));
                }
                out.push_str("\n## Changes\n\n");
                for change in &self.changes {
                    let status = if is_applied(change) {
                        "Applied"
                    } else if change.manual {
                        "Manual"
                    } else {
                        "Pending"
                    };
                    out.push_str(&format!(
                        "### [{status}] {} · {} ({})\n\n- File: `{}`\n- Title: {}\n- Detail: {}\n",
                        change.category.id(),
                        severity(change.severity),
                        change.code.as_deref().unwrap_or(change.category.id()),
                        change.file.display(),
                        change.title,
                        change.detail,
                    ));
                    if !change.symbol.is_empty() {
                        out.push_str(&format!("- Symbol: `{}`\n", change.symbol));
                    }
                    out.push('\n');
                }
                if !self.notes.is_empty() {
                    out.push_str("## Notes\n\n");
                    for note in &self.notes {
                        out.push_str(&format!("- {note}\n"));
                    }
                }
                out
            }
            MigrationReportFormat::Html => {
                let mut out = String::from(
                    "<!doctype html><meta charset=\"utf-8\"><title>Migration Summary</title><h1>Migration Summary</h1>",
                );
                out.push_str(&format!(
                    "<p>Total changes: {}</p><p>Applied: {applied_count}</p><p>Pending: {pending}</p><p>Manual: {manual}</p>",
                    self.changes.len()
                ));
                out.push_str("<h2>By category</h2><table><tr><th>Category</th><th>Count</th></tr>");
                for category in MigrationCategory::ALL {
                    out.push_str(&format!(
                        "<tr><td>{}</td><td>{}</td></tr>",
                        escape(category.id()),
                        category_count(category)
                    ));
                }
                out.push_str("</table><h2>Changes</h2><ul>");
                for change in &self.changes {
                    let status = if is_applied(change) {
                        "Applied"
                    } else if change.manual {
                        "Manual"
                    } else {
                        "Pending"
                    };
                    out.push_str(&format!(
                        "<li><strong>[{status}] {} · {} — {}</strong><br>File: <code>{}</code><br>Detail: {}</li>",
                        escape(change.category.id()),
                        escape(severity(change.severity)),
                        escape(&change.title),
                        escape(&change.file.display().to_string()),
                        escape(&change.detail),
                    ));
                }
                out.push_str("</ul>");
                if !self.notes.is_empty() {
                    out.push_str("<h2>Notes</h2><ul>");
                    for note in &self.notes {
                        out.push_str(&format!("<li>{}</li>", escape(note)));
                    }
                    out.push_str("</ul>");
                }
                out
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(id: &str, category: MigrationCategory, manual: bool) -> MigrationChange {
        MigrationChange {
            id: id.into(),
            category,
            severity: DiagnosticSeverity::Warning,
            module: "entry".into(),
            title: "Update <config>".into(),
            detail: "Adjust the manifest".into(),
            file: "entry/oh-package.json5".into(),
            line: 1,
            column: 1,
            before: "a".into(),
            after: "b".into(),
            symbol: "modelVersion".into(),
            code: Some("config-model".into()),
            manual,
        }
    }

    #[test]
    fn migration_summary_marks_applied_and_manual_entries_in_both_formats() {
        let plan = MigrationPlan {
            files: 2,
            changes: vec![
                change("a", MigrationCategory::Configuration, false),
                change("b", MigrationCategory::Model, true),
            ],
            notes: vec!["Review permissions".into()],
        };
        let markdown = plan.render_report(&["a".into()], MigrationReportFormat::Markdown);
        assert!(markdown.contains("Applied: 1"));
        assert!(markdown.contains("Manual: 1"));
        assert!(markdown.contains("### [Applied] configuration · Warning"));
        assert!(markdown.contains("### [Manual] model · Warning"));
        let html = plan.render_report(&["a".into()], MigrationReportFormat::Html);
        assert!(html.contains("Update &lt;config&gt;"));
        assert!(html.contains("[Applied] configuration"));
        assert!(html.contains("<li>Review permissions</li>"));
    }

    #[test]
    fn manual_or_unchanged_changes_are_not_applicable() {
        let mut item = change("a", MigrationCategory::Api, false);
        assert!(item.applicable());
        item.after = item.before.clone();
        assert!(!item.applicable());
        item.after = "b".into();
        item.manual = true;
        assert!(!item.applicable());
    }

    #[test]
    fn model_version_targets_validate_supported_destinations_newest_first() {
        assert_eq!(supported_model_version(" 26.0.0 "), Some("26.0.0"));
        assert_eq!(supported_model_version("9.9.9"), None);
        assert_eq!(compare_model_versions("6.1.0", "6.0.2"), Ordering::Greater);
        assert_eq!(compare_model_versions("5.0.0", "5.0.0"), Ordering::Equal);
        let targets = model_version_targets(["5.0.0", "6.0.0"]);
        assert_eq!(targets.first().map(String::as_str), Some("26.0.0"));
        assert!(targets.contains(&"6.0.0".to_owned()));
        assert!(!targets.contains(&"5.1.1".to_owned()));
        let current = MigrationModelVersions {
            hvigor: Some("5.0.0".into()),
            ohpm: Some("6.0.0".into()),
            targets,
        };
        assert!(current.needs_migration("6.0.1"));
        assert!(!current.needs_migration("5.0.0"));
    }
}
