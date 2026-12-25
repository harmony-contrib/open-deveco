//! CodeScanner compliance and security scan DTOs.
//!
//! The static analysis itself lives in the language backend; these types are
//! shared by the service trait, report exports and the docked tool window.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CodeScannerCategory {
    PrivacyCompliance,
    Security,
    ApiCompliance,
}

impl CodeScannerCategory {
    pub const ALL: [Self; 3] = [Self::PrivacyCompliance, Self::Security, Self::ApiCompliance];

    pub fn id(self) -> &'static str {
        match self {
            Self::PrivacyCompliance => "privacy",
            Self::Security => "security",
            Self::ApiCompliance => "api",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CodeScanRisk {
    Critical,
    High,
    Medium,
    Low,
}

impl CodeScanRisk {
    pub const ALL: [Self; 4] = [Self::Critical, Self::High, Self::Medium, Self::Low];

    pub fn id(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }

    /// DevEco CodeScanner severity bucket for this risk.
    pub fn severity(self) -> CodeScannerSeverity {
        match self {
            Self::Critical => CodeScannerSeverity::Fatal,
            Self::High => CodeScannerSeverity::Error,
            Self::Medium | Self::Low => CodeScannerSeverity::Warn,
        }
    }
}

/// CodeScanner result severity, matching the DevEco Studio toolbar filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CodeScannerSeverity {
    Fatal,
    Error,
    Warn,
}

impl CodeScannerSeverity {
    pub const ALL: [Self; 3] = [Self::Fatal, Self::Error, Self::Warn];

    pub fn id(self) -> &'static str {
        match self {
            Self::Fatal => "fatal",
            Self::Error => "error",
            Self::Warn => "warn",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeScannerConfig {
    /// Selected module names. An empty list scans every module in the project.
    pub modules: Vec<String>,
    /// Enabled rule categories. An empty list means all categories.
    pub categories: Vec<CodeScannerCategory>,
    /// Project-relative path prefixes or glob patterns to skip.
    pub exclude: Vec<String>,
    /// Include C and C++ sources in target traversal.
    pub include_native: bool,
}

impl Default for CodeScannerConfig {
    fn default() -> Self {
        Self {
            modules: Vec::new(),
            categories: CodeScannerCategory::ALL.to_vec(),
            exclude: Vec::new(),
            include_native: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeScanRequest {
    pub root: PathBuf,
    pub config: CodeScannerConfig,
}

/// A one-based source range replacement suggested by a scanner rule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeScannerFix {
    pub title: String,
    pub start_line: usize,
    pub start_column: usize,
    pub end_line: usize,
    pub end_column: usize,
    pub replacement: String,
    /// Safe to apply without asking for additional edits.
    pub automatic: bool,
}

/// One location on an engine-reported execution path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeScannerTraceStep {
    /// Human-readable step description. Empty when the engine omitted one.
    pub message: String,
    /// Absolute or project-relative path reported by the engine.
    pub file: PathBuf,
    /// One-based line and column of the trace step.
    pub line: usize,
    pub column: usize,
}

/// Execution path reported by the scanner engine for a finding.
///
/// Steps stay in the order the engine reported them. An absent trace or one
/// without steps means no path was reported; hosts must not synthesize a
/// trace from the finding location alone.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeScannerTrace {
    /// Optional summary for the flow, matching SARIF `codeFlows[].message`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Ordered code-flow locations reported by the engine.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<CodeScannerTraceStep>,
}

impl CodeScannerTrace {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeScannerFinding {
    /// Stable rule identifier such as `privacy/clipboard-access`.
    pub rule: String,
    pub category: CodeScannerCategory,
    pub risk: CodeScanRisk,
    pub title: String,
    pub message: String,
    pub file: PathBuf,
    /// One-based line and column of the finding.
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    pub end_column: usize,
    pub module: Option<String>,
    pub snippet: String,
    pub fix: Option<CodeScannerFix>,
    pub reference: Option<String>,
    /// Execution path reported by the engine. `None` or empty steps mean the
    /// engine did not report a trace for this finding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_trace: Option<CodeScannerTrace>,
}

impl CodeScannerFinding {
    /// The engine-reported execution trace, only when it contains steps.
    pub fn reported_trace(&self) -> Option<&CodeScannerTrace> {
        self.execution_trace
            .as_ref()
            .filter(|trace| !trace.steps.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeScannerReport {
    pub root: PathBuf,
    pub engine: String,
    pub scanned_files: usize,
    pub duration_ms: u64,
    pub config: CodeScannerConfig,
    pub findings: Vec<CodeScannerFinding>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeScannerFormat {
    Json,
    Sarif,
    Html,
    Markdown,
}

impl CodeScannerFormat {
    pub const ALL: [Self; 4] = [Self::Json, Self::Sarif, Self::Html, Self::Markdown];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Sarif => "sarif",
            Self::Html => "html",
            Self::Markdown => "md",
        }
    }
}

/// Availability of the built-in engine and optional SDK-bundled scanner tool.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeScannerAvailability {
    /// The pure-Rust static analyzer always works without external tools.
    pub builtin_available: bool,
    pub sdk_available: bool,
    pub sdk_root: Option<PathBuf>,
    /// Optional external scanner detected from configuration or environment.
    pub external_tool: Option<PathBuf>,
    pub external_available: bool,
    pub warnings: Vec<String>,
}

/// Optional external scanner boundary. A host may implement this trait for an
/// SDK-provided CLI while the built-in static analyzer remains the fallback.
pub trait ExternalCodeScanner: Send + Sync {
    fn available(&self) -> bool;
    fn tool_path(&self) -> Option<PathBuf> {
        None
    }
    fn scan(
        &self,
        request: &CodeScanRequest,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> crate::CoreResult<CodeScannerReport>;
}

#[cfg(test)]
mod tests {
    use super::{
        CodeScanRisk, CodeScannerCategory, CodeScannerFinding, CodeScannerSeverity,
        CodeScannerTrace, CodeScannerTraceStep,
    };
    use std::path::PathBuf;

    #[test]
    fn risk_maps_to_deveco_severity_buckets() {
        assert_eq!(
            CodeScanRisk::Critical.severity(),
            CodeScannerSeverity::Fatal
        );
        assert_eq!(CodeScanRisk::High.severity(), CodeScannerSeverity::Error);
        assert_eq!(CodeScanRisk::Medium.severity(), CodeScannerSeverity::Warn);
        assert_eq!(CodeScanRisk::Low.severity(), CodeScannerSeverity::Warn);
        assert_eq!(
            CodeScannerSeverity::ALL.map(CodeScannerSeverity::id),
            ["fatal", "error", "warn"]
        );
    }

    fn finding(trace: Option<CodeScannerTrace>) -> CodeScannerFinding {
        CodeScannerFinding {
            rule: "security/plaintext-http".into(),
            category: CodeScannerCategory::Security,
            risk: CodeScanRisk::High,
            title: "Plaintext HTTP endpoint".into(),
            message: "Use HTTPS".into(),
            file: PathBuf::from("entry/src/main/ets/pages/Index.ets"),
            line: 4,
            column: 1,
            end_line: 4,
            end_column: 8,
            module: None,
            snippet: String::new(),
            fix: None,
            reference: None,
            execution_trace: trace,
        }
    }

    #[test]
    fn execution_trace_serializes_and_only_counts_reported_steps() {
        let step = CodeScannerTraceStep {
            message: "Sink".into(),
            file: PathBuf::from("entry/src/main/ets/pages/Index.ets"),
            line: 4,
            column: 1,
        };
        let trace = CodeScannerTrace {
            message: Some("Reported call chain".into()),
            steps: vec![step.clone()],
        };
        assert!(!trace.is_empty());
        let with_trace = finding(Some(trace.clone()));
        assert_eq!(with_trace.reported_trace(), Some(&trace));
        let json = serde_json::to_string(&with_trace).unwrap();
        assert!(json.contains("execution_trace"));
        let restored: CodeScannerFinding = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.execution_trace, Some(trace));

        let without_trace: CodeScannerFinding =
            serde_json::from_str(&serde_json::to_string(&finding(None)).unwrap()).unwrap();
        assert!(without_trace.execution_trace.is_none());
        assert!(without_trace.reported_trace().is_none());

        let empty = CodeScannerTrace {
            message: Some("No locations".into()),
            steps: Vec::new(),
        };
        assert!(empty.is_empty());
        assert_eq!(finding(Some(empty)).reported_trace(), None);

        // Reports written before execution traces existed still deserialize.
        let legacy = "{\"rule\":\"api/x\",\"category\":\"ApiCompliance\",\"risk\":\"Low\",\"title\":\"t\",\"message\":\"m\",\"file\":\"a.ets\",\"line\":1,\"column\":1,\"end_line\":1,\"end_column\":2,\"module\":null,\"snippet\":\"\",\"fix\":null,\"reference\":null}";
        let legacy: CodeScannerFinding = serde_json::from_str(legacy).unwrap();
        assert!(legacy.execution_trace.is_none());
    }
}
