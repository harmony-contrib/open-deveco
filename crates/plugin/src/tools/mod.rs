//! Locally trusted development tools, separate from the Wasm execution environment.
//! A guest only declares an extension ID. Even its display title, native executable,
//! parameters and working directory come from an independently trusted profile.
mod coverage;
pub mod dap_ai;
mod report;
mod runner;
pub use report::{
    Format, Output, validate_cases, validate_operation, validate_report, validate_result,
    validate_selection,
};

use crate::api::{Catalog, TestRequest, TestTarget};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEBUG: &str = "debug.adapter";
pub const MCP: &str = "mcp.server";

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profiles {
    #[serde(default)]
    tools: Vec<Profile>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub title: String,
    pub plugin: String,
    pub contribution: String,
    pub point: String,
    pub workspace: PathBuf,
    pub executable: PathBuf,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub format: Format,
    #[serde(default)]
    pub test_cases: bool,
    #[serde(default)]
    pub test_coverage: bool,
    pub test_debug: Option<TestTarget>,
    /// launch/attach for DAP, e.g. tools/list or tools/call for MCP.
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub params: serde_json::Map<String, Value>,
    #[serde(default)]
    pub adapter: String,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
}

fn default_timeout() -> u64 {
    30
}

impl Profiles {
    /// Read only the application's user configuration, never a project file.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > 1 << 20 {
            return Err("Tool configuration exceeds 1 MiB".into());
        }
        let profiles: Self = toml::from_slice(bytes).map_err(|e| e.to_string())?;
        let mut seen = BTreeSet::new();
        for tool in &profiles.tools {
            if (tool.test_cases || tool.test_coverage)
                && (tool.point != "test.runner" || tool.format != Format::Json)
                || tool.test_debug.as_ref().is_some_and(|target| {
                    tool.point != DEBUG
                        || target.runner.trim().is_empty()
                        || !report::valid_case(&target.suite, &target.name)
                })
                || !tool.format.accepts(&tool.point)
                || tool.id.starts_with("wasm:")
                || !seen.insert(&tool.id)
                || tool.id.trim().is_empty()
                || tool.title.trim().is_empty()
                || tool.title.chars().any(char::is_control)
                || !tool.executable.is_absolute()
                || !tool.workspace.is_absolute()
                || !(1..=600).contains(&tool.timeout_secs)
                || !tool.contribution.starts_with(&format!("{}.", tool.plugin))
            {
                return Err(format!(
                    "Invalid or duplicate local tool profile {}",
                    tool.id
                ));
            }
            let valid = match tool.point.as_str() {
                DEBUG => {
                    !tool.adapter.is_empty() && matches!(tool.method.as_str(), "launch" | "attach")
                }
                MCP => matches!(
                    tool.method.as_str(),
                    "tools/list"
                        | "tools/call"
                        | "resources/list"
                        | "resources/read"
                        | "prompts/list"
                        | "prompts/get"
                ),
                _ => !tool.point.is_empty() && tool.method.is_empty() && tool.params.is_empty(),
            };
            if !valid {
                return Err(format!("Invalid protocol for {}", tool.id));
            }
        }
        Ok(profiles)
    }

    /// Resolve against one immutable snapshot. Recheck on the worker, immediately
    /// before starting the process. An alternate project cannot inherit a profile.
    pub fn available<'a>(
        &'a self,
        catalog: &'a Catalog,
        root: &'a Path,
    ) -> impl Iterator<Item = &'a Profile> {
        self.tools.iter().filter(move |profile| {
            catalog.workspace_active
                && profile.workspace == root
                && catalog.contributions(&profile.point, 1).any(|entry| {
                    entry.plugin_id == profile.plugin
                        && entry.id == profile.contribution
                        && !entry.executable
                })
                && catalog.has_permission(&profile.plugin, &format!("extension.{}", profile.point))
        })
    }
}

impl crate::PluginHost {
    /// The profile path and contribution must match the same active workspace snapshot.
    pub fn tool_available(&self, profiles: &Profiles, id: &str, generation: u64) -> bool {
        let state = self.snapshot();
        state.catalog.generation == generation
            && state.workspace.as_ref().is_some_and(|workspace| {
                profiles
                    .available(&state.catalog, Path::new(workspace))
                    .any(|profile| profile.id == id)
            })
    }
}

/// A finished task. Both bounded streams survive unsuccessful exits.
pub struct TaskOutput {
    pub stdout: String,
    pub stderr: String,
    pub status: std::process::ExitStatus,
}

impl Profile {
    /// Keep external tools on the same cancellable, bounded direct-child runner.
    pub fn run_task(&self, cancelled: impl Fn() -> bool) -> Result<TaskOutput, String> {
        if self.point != "run.task"
            || self.format != Format::Text
            || self.test_cases
            || self.test_coverage
            || !self.workspace.is_absolute()
            || !self.executable.is_absolute()
            || !(1..=600).contains(&self.timeout_secs)
        {
            return Err("Expected an absolute, bounded external task".into());
        }
        match runner::run(
            self,
            &TestRequest::Run,
            Duration::from_secs(self.timeout_secs),
            cancelled,
        )? {
            runner::Completion::Process(result) => Ok(result),
            runner::Completion::Mcp(_) => unreachable!("run.task never starts MCP"),
        }
    }

    /// Run an explicitly selected task or a single MCP transaction. DAP sessions
    /// must be handed to the embedding application's debugger service instead.
    pub fn run(&self, cancelled: impl Fn() -> bool) -> Result<Output, String> {
        self.run_operation(&TestRequest::Run, cancelled)
    }

    pub fn run_operation(
        &self,
        operation: &TestRequest,
        cancelled: impl Fn() -> bool,
    ) -> Result<Output, String> {
        if self.point == DEBUG {
            return Err("This profile requires a debug session".into());
        }
        let operation = if self.format == Format::Lcov && *operation == TestRequest::Run {
            &TestRequest::Coverage
        } else {
            operation
        };
        validate_selection(
            self.test_cases,
            self.test_coverage || self.format == Format::Lcov,
            operation,
        )?;
        let output = match runner::run(
            self,
            operation,
            Duration::from_secs(self.timeout_secs),
            cancelled,
        )? {
            runner::Completion::Mcp(response) => Output::Text(response),
            runner::Completion::Process(task) => self.format.decode(
                &self.point,
                &self.workspace,
                task.stdout,
                task.stderr,
                task.status,
            )?,
        };
        if let Output::Report(report) = &output {
            validate_result(self.test_cases, operation, report)?;
        }
        Ok(output)
    }
}
