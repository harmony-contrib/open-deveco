//! ArkGuard WhiteScan trusted-list DTOs and comment-preserving rule merging.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum WhiteScanCategory {
    StringAccess,
    JsonModel,
    Reflection,
    NapiExport,
    NavigationRoute,
    DynamicImport,
    Worker,
    HarExport,
    NamespaceExport,
    RecordProperty,
    CustomDecorator,
    ValueBucket,
    SoApi,
}

impl WhiteScanCategory {
    pub const ALL: [Self; 13] = [
        Self::StringAccess,
        Self::JsonModel,
        Self::Reflection,
        Self::NapiExport,
        Self::NavigationRoute,
        Self::DynamicImport,
        Self::Worker,
        Self::HarExport,
        Self::NamespaceExport,
        Self::RecordProperty,
        Self::CustomDecorator,
        Self::ValueBucket,
        Self::SoApi,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum WhiteScanDirective {
    KeepPropertyName,
    KeepFileName,
    KeepGlobalName,
    KeepFile,
}

impl WhiteScanDirective {
    pub const ALL: [Self; 4] = [
        Self::KeepPropertyName,
        Self::KeepFileName,
        Self::KeepGlobalName,
        Self::KeepFile,
    ];

    pub fn flag(self) -> &'static str {
        match self {
            Self::KeepPropertyName => "-keep-property-name",
            Self::KeepFileName => "-keep-file-name",
            Self::KeepGlobalName => "-keep-global-name",
            Self::KeepFile => "-keep",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhiteScanEntry {
    pub category: WhiteScanCategory,
    pub directive: WhiteScanDirective,
    pub value: String,
    pub module: String,
    /// Source file that introduced the requirement, when available.
    pub file: Option<PathBuf>,
    /// One-based line number in `file`.
    pub line: usize,
    pub reason: String,
    pub sample: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhiteScanManual {
    pub category: WhiteScanCategory,
    pub expression: String,
    pub module: String,
    pub file: Option<PathBuf>,
    pub line: usize,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhiteScanModuleInfo {
    pub name: String,
    pub path: PathBuf,
    pub kind: Option<String>,
    pub property_obfuscation: bool,
    pub filename_obfuscation: bool,
    pub export_obfuscation: bool,
    pub toplevel_obfuscation: bool,
    pub rule_files: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhiteScanRequest {
    pub root: PathBuf,
    /// Empty scans every detected module.
    pub modules: Vec<String>,
    /// Build variant whose module profile is inspected.
    pub mode: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhiteScanReport {
    pub root: PathBuf,
    pub engine: String,
    pub duration_ms: u64,
    pub scanned_files: usize,
    pub entries: Vec<WhiteScanEntry>,
    pub manual: Vec<WhiteScanManual>,
    pub modules: Vec<WhiteScanModuleInfo>,
    pub warnings: Vec<String>,
}

pub const MANAGED_START: &str = "# >>> Open-DevEco WhiteScan trusted list >>>";
pub const MANAGED_END: &str = "# <<< Open-DevEco WhiteScan trusted list <<<";

fn flag_directive(flag: &str) -> Option<WhiteScanDirective> {
    WhiteScanDirective::ALL
        .into_iter()
        .find(|directive| directive.flag() == flag)
}

fn valid_value(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty() && !value.contains(['\r', '\n', '\0'])).then_some(value)
}

/// Merge trusted-list entries into an ArkGuard rule file while keeping every
/// pre-existing directive, comment and unrelated line untouched.
///
/// Generated lines live in one managed block at the end of the file. Running
/// the merge again replaces that block, so applying a new selection updates
/// the trusted list idempotently instead of appending duplicates.
pub fn merge_whitescan_rules(existing: &str, entries: &[WhiteScanEntry]) -> String {
    let eol = if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut lines: Vec<String> = existing
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned())
        .collect();
    if lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let mut start = None;
    let mut end = None;
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed == MANAGED_START && start.is_none() {
            start = Some(index);
        } else if trimmed == MANAGED_END && start.is_some() {
            end = Some(index);
            break;
        }
    }
    if let (Some(start), Some(end)) = (start, end) {
        lines.drain(start..=end);
    }

    // Keep existing list entries so the managed block never duplicates a
    // value the file already keeps explicitly.
    let mut present = std::collections::BTreeMap::<WhiteScanDirective, BTreeSet<String>>::new();
    let mut list: Option<WhiteScanDirective> = None;
    for line in &lines {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('-') {
            let mut parts = rest.split_whitespace();
            let directive = flag_directive(&format!("-{}", parts.next().unwrap_or_default()));
            list = directive;
            if let Some(directive) = directive
                && let Some(value) = parts.next()
            {
                present
                    .entry(directive)
                    .or_default()
                    .insert(value.to_owned());
            }
        } else if let Some(directive) = list
            && let Some(value) = valid_value(trimmed)
        {
            present
                .entry(directive)
                .or_default()
                .insert(value.to_owned());
        }
    }

    let mut grouped = std::collections::BTreeMap::<WhiteScanDirective, BTreeSet<String>>::new();
    for entry in entries {
        let Some(value) = valid_value(&entry.value) else {
            continue;
        };
        if present
            .get(&entry.directive)
            .is_some_and(|values| values.contains(value))
        {
            continue;
        }
        grouped
            .entry(entry.directive)
            .or_default()
            .insert(value.to_owned());
    }

    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    if !grouped.is_empty() {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(MANAGED_START.to_owned());
        for directive in WhiteScanDirective::ALL {
            let Some(values) = grouped.get(&directive) else {
                continue;
            };
            lines.push(directive.flag().to_owned());
            lines.extend(values.iter().cloned());
        }
        lines.push(MANAGED_END.to_owned());
    }
    if lines.is_empty() {
        String::new()
    } else {
        let mut out = lines.join(eol);
        out.push_str(eol);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(directive: WhiteScanDirective, value: &str) -> WhiteScanEntry {
        WhiteScanEntry {
            category: WhiteScanCategory::StringAccess,
            directive,
            value: value.into(),
            module: "entry".into(),
            file: None,
            line: 1,
            reason: "test".into(),
            sample: String::new(),
        }
    }

    #[test]
    fn merges_without_losing_existing_comments_and_replaces_managed_block() {
        let original = "# keep me\n-enable-property-obfuscation\n-keep\n./src/**/Api.ets\n";
        let merged = merge_whitescan_rules(
            original,
            &[
                entry(WhiteScanDirective::KeepPropertyName, "userId"),
                entry(WhiteScanDirective::KeepPropertyName, "userId"),
                entry(WhiteScanDirective::KeepFileName, "pages/Index.ets"),
            ],
        );
        assert!(merged.starts_with(original));
        assert!(merged.contains(MANAGED_START));
        assert_eq!(merged.matches("userId").count(), 1);
        assert!(merged.contains("-keep-property-name\nuserId\n"));
        assert!(merged.contains("-keep-file-name\npages/Index.ets\n"));

        let updated = merge_whitescan_rules(
            &merged,
            &[entry(WhiteScanDirective::KeepPropertyName, "tenantId")],
        );
        assert!(updated.contains("# keep me"));
        assert!(updated.contains("-keep\n./src/**/Api.ets"));
        assert!(!updated.contains("userId"));
        assert!(updated.contains("tenantId"));
        assert_eq!(updated.matches(MANAGED_START).count(), 1);
    }

    #[test]
    fn skips_values_already_kept_and_removes_an_emptied_block() {
        let existing = "-keep-property-name\nuserId\n-keep-file-name\npages/Index.ets\n";
        let same = merge_whitescan_rules(
            existing,
            &[
                entry(WhiteScanDirective::KeepPropertyName, "userId"),
                entry(WhiteScanDirective::KeepFileName, "pages/Index.ets"),
            ],
        );
        assert_eq!(same, existing);

        let with_block = merge_whitescan_rules(
            existing,
            &[entry(WhiteScanDirective::KeepPropertyName, "tenantId")],
        );
        assert!(with_block.contains(MANAGED_START));
        assert_eq!(merge_whitescan_rules(&with_block, &[]), existing);
    }

    #[test]
    fn preserves_crlf_and_rejects_multiline_values() {
        let original = "# head\r\n-enable-filename-obfuscation\r\n";
        let merged = merge_whitescan_rules(
            original,
            &[
                entry(WhiteScanDirective::KeepFileName, "bad\nline"),
                entry(WhiteScanDirective::KeepFileName, "pages/Index.ets"),
            ],
        );
        assert!(!merged.contains("bad"));
        assert!(merged.contains("pages/Index.ets\r\n"));
        assert!(!merged.replace("\r\n", "").contains('\n'));
    }
}
