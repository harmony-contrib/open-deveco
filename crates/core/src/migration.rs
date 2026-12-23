//! Guided project migration plan, previewable changes and summary reports.
use crate::{DiagnosticSeverity, ModuleInfo};
use std::path::PathBuf;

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
}
