//! Cross-domain plugin extension point contracts and bounded pre-lifecycle hooks.
//!
//! Defines strongly-typed DTOs and `ExtensionPoint` contracts for:
//! - `run.configurationType`: Declarative + Wasm-driven Run/Debug configurations & runnable matching
//! - Pre-lifecycle hooks (`document.willSave`, `build.before`, `vcs.preCommit`) with bounded timeouts
//! - HarmonyOS domain extension points (`device.inspectorAction`, `profiler.analyzer`,
//!   `preview.inspectorExtension`, `ai.inlineCompletion`, `ai.contextProvider`, `ai.tool`)

use super::Catalog;
use super::point::ExtensionPoint;
use super::service::PluginService;
use super::vcs::valid_path;
use super::{Extension, Request};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Extension point IDs managed across IDE subsystems.
pub const POINT_RUN_CONFIGURATION_TYPE: &str = "run.configurationType";
pub const POINT_DEVICE_INSPECTOR_ACTION: &str = "device.inspectorAction";
pub const POINT_PROFILER_ANALYZER: &str = "profiler.analyzer";
pub const POINT_PREVIEW_INSPECTOR_EXTENSION: &str = "preview.inspectorExtension";
pub const POINT_AI_INLINE_COMPLETION: &str = "ai.inlineCompletion";
pub const POINT_AI_CONTEXT_PROVIDER: &str = "ai.contextProvider";
pub const POINT_AI_TOOL: &str = "ai.tool";
pub const POINT_IDE_EVENTS: &str = "ide.events";

/// Pre-lifecycle hook names supported both via `ide.events` subscriptions and direct extension points.
pub const EVENT_DOCUMENT_WILL_SAVE: &str = "document.willSave";
pub const EVENT_BUILD_BEFORE: &str = "build.before";
pub const EVENT_VCS_PRE_COMMIT: &str = "vcs.preCommit";

/// Default bounded wall-clock timeout for synchronous pre-lifecycle hooks (2.5 seconds).
pub const DEFAULT_PRE_HOOK_TIMEOUT_MS: u64 = 2_500;
/// Minimum allowed pre-lifecycle hook timeout (500 ms).
pub const MIN_PRE_HOOK_TIMEOUT_MS: u64 = 500;
/// Maximum allowed pre-lifecycle hook timeout (5 seconds).
pub const MAX_PRE_HOOK_TIMEOUT_MS: u64 = 5_000;
/// Maximum document buffer payload forwarded to `document.willSave` or `ai.inlineCompletion`.
pub const MAX_HOOK_TEXT_BYTES: usize = 512 * 1024;
/// Maximum time allowed for bounded interactive plugin domain invokes (5 seconds).
pub const DEFAULT_DOMAIN_TIMEOUT_MS: u64 = 5_000;

/// Clamp a pre-lifecycle hook timeout into the safe `[500, 5000]` ms interactive window.
pub fn clamp_hook_timeout_ms(raw: Option<u64>) -> u64 {
    raw.unwrap_or(DEFAULT_PRE_HOOK_TIMEOUT_MS)
        .clamp(MIN_PRE_HOOK_TIMEOUT_MS, MAX_PRE_HOOK_TIMEOUT_MS)
}

/// Execute a potentially slow plugin invocation on a dedicated worker thread with a hard
/// wall-clock deadline and cooperative cancellation polling so a hung guest never freezes
/// document saves, builds, or commits.
pub fn invoke_with_timeout<T, F>(
    timeout: Duration,
    cancel: Option<&AtomicBool>,
    label: &str,
    work: F,
) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        return Err(format!("{label} cancelled"));
    }
    let (tx, rx) = mpsc::sync_channel::<Result<T, String>>(1);
    std::thread::Builder::new()
        .name(format!(
            "plugin-hook-{}",
            label
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .take(24)
                .collect::<String>()
        ))
        .spawn(move || {
            let _ = tx.send(work());
        })
        .map_err(|err| format!("{label} thread spawn failed: {err}"))?;

    let deadline = Instant::now() + timeout;
    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
            return Err(format!("{label} cancelled"));
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(format!(
                "{label} timed out after {} ms",
                timeout.as_millis()
            ));
        }
        let slice = (deadline - now).min(Duration::from_millis(25));
        match rx.recv_timeout(slice) {
            Ok(result) => return result,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(format!("{label} aborted unexpectedly"));
            }
        }
    }
}

fn extension_timeout_ms(ext: &Extension, default_ms: u64) -> u64 {
    ext.config
        .get("timeout_ms")
        .and_then(|v| v.as_u64())
        .map(|ms| ms.clamp(MIN_PRE_HOOK_TIMEOUT_MS, MAX_PRE_HOOK_TIMEOUT_MS))
        .unwrap_or(default_ms)
}

fn extension_fail_open(ext: &Extension) -> bool {
    ext.config
        .get("fail_open")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

fn safe_token(s: &str, max_len: usize) -> bool {
    let trimmed = s.trim();
    !trimmed.is_empty() && trimmed.len() <= max_len && !trimmed.chars().any(char::is_control)
}

fn safe_optional_text(s: &str, max_len: usize) -> bool {
    s.len() <= max_len
}

fn subscribed_pre_hook_extensions<'a>(catalog: &'a Catalog, event: &str) -> Vec<&'a Extension> {
    let direct_perm = format!("extension.{event}");
    let mut matches: Vec<&Extension> = catalog
        .extensions
        .iter()
        .filter(|ext| {
            let enabled = catalog
                .plugins
                .iter()
                .any(|plugin| plugin.id == ext.plugin_id && plugin.enabled);
            if !enabled || !ext.executable || ext.version != 1 {
                return false;
            }
            if ext.point == POINT_IDE_EVENTS {
                catalog.has_permission(&ext.plugin_id, "extension.ide.events")
                    && ext
                        .config
                        .get("events")
                        .and_then(|v| v.as_array())
                        .is_some_and(|list| list.iter().any(|item| item.as_str() == Some(event)))
            } else if ext.point == event {
                catalog.has_permission(&ext.plugin_id, &direct_perm)
            } else {
                false
            }
        })
        .collect();
    matches.sort_by(|a, b| a.plugin_id.cmp(&b.plugin_id).then(a.id.cmp(&b.id)));
    matches
}

// ---------------------------------------------------------------------------
// 1. `run.configurationType` — Declarative + Wasm-driven Run/Debug Configurations
// ---------------------------------------------------------------------------

/// Input field type rendered in the Run/Debug Configurations GUI form.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginRunFieldKind {
    #[default]
    Text,
    Boolean,
    Choice,
    Path,
    Env,
}

/// Declarative GUI form field contributed by a `run.configurationType` plugin.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginRunFieldSpec {
    pub key: String,
    pub label: String,
    pub kind: PluginRunFieldKind,
    #[serde(rename = "default")]
    pub default_value: String,
    pub placeholder: String,
    pub options: Vec<String>,
    pub required: bool,
    pub help: String,
}

/// Declarative Before-Launch step preset declared inside `run.configurationType` config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PluginBeforeLaunchSpec {
    SyncProject,
    Build,
    CleanBuild,
    HvigorTask {
        name: String,
        #[serde(default)]
        module: Option<String>,
    },
    ExternalTool {
        command: String,
    },
}

/// Raw extension manifest configuration for `run.configurationType`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginRunConfigManifest {
    pub type_id: String,
    pub title: String,
    pub description: String,
    pub supports_debug: bool,
    pub runnable_kinds: Vec<String>,
    pub fields: Vec<PluginRunFieldSpec>,
    pub default_args: Vec<String>,
    pub default_before_launch: Vec<PluginBeforeLaunchSpec>,
    pub command: String,
    pub timeout_ms: Option<u64>,
}

/// Normalized host descriptor for an enabled `run.configurationType` contribution.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PluginRunConfigurationType {
    pub id: String,
    pub plugin_id: String,
    pub type_id: String,
    pub title: String,
    pub description: String,
    pub supports_debug: bool,
    pub runnable_kinds: Vec<String>,
    pub fields: Vec<PluginRunFieldSpec>,
    pub default_args: Vec<String>,
    pub default_before_launch: Vec<PluginBeforeLaunchSpec>,
    pub command: String,
    pub executable: bool,
    pub timeout_ms: u64,
}

impl PluginRunConfigurationType {
    pub fn matches_runnable(&self, runnable_kind: &str) -> bool {
        let candidate = runnable_kind.trim();
        if candidate.is_empty() {
            return false;
        }
        self.runnable_kinds.iter().any(|pattern| {
            let pat = pattern.trim();
            !pat.is_empty() && (pat == candidate || pat == "*" || candidate.ends_with(pat))
        }) || candidate == self.id
            || candidate == self.type_id
    }

    pub fn validate_fields(&self, values: &BTreeMap<String, String>) -> Vec<String> {
        let mut errors = Vec::new();
        for field in &self.fields {
            let val = values
                .get(&field.key)
                .map(String::as_str)
                .unwrap_or(&field.default_value)
                .trim();
            if field.required && val.is_empty() {
                let name = if field.label.trim().is_empty() {
                    field.key.as_str()
                } else {
                    field.label.as_str()
                };
                errors.push(format!("Missing required field '{name}'"));
            }
            if field.kind == PluginRunFieldKind::Choice
                && !field.options.is_empty()
                && !val.is_empty()
                && !field.options.iter().any(|opt| opt == val)
            {
                errors.push(format!(
                    "Invalid value '{val}' for '{}'; expected one of: {}",
                    field.key,
                    field.options.join(", ")
                ));
            }
        }
        errors
    }

    pub fn rendered_command(&self, values: &BTreeMap<String, String>) -> String {
        let mut out = self.command.clone();
        for field in &self.fields {
            let val = values
                .get(&field.key)
                .filter(|v| !v.is_empty())
                .unwrap_or(&field.default_value);
            out = out.replace(&format!("{{field.{}}}", field.key), val);
            out = out.replace(&format!("{{{}}}", field.key), val);
        }
        out
    }
}

/// Operation requested from an executable `run.configurationType` Wasm handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginRunConfigAction {
    Validate,
    Run,
}

/// Request payload dispatched to `run.configurationType`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRunConfigInput {
    pub action: PluginRunConfigAction,
    pub type_id: String,
    pub config_name: String,
    pub workspace_root: String,
    pub module_name: String,
    pub product_name: String,
    pub target_name: String,
    pub build_mode: String,
    pub debug: bool,
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
    #[serde(default)]
    pub runnable_kind: Option<String>,
    #[serde(default)]
    pub runnable_name: Option<String>,
    #[serde(default)]
    pub file_path: Option<String>,
}

/// Structured output returned by `run.configurationType` handlers.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginRunConfigOutput {
    pub valid: bool,
    pub errors: Vec<String>,
    pub logs: Vec<String>,
    pub summary: String,
    pub exit_code: i32,
}

/// Strongly-typed `ExtensionPoint` binding for `run.configurationType`.
pub struct RunConfigurationTypePoint;

impl ExtensionPoint for RunConfigurationTypePoint {
    const ID: &'static str = POINT_RUN_CONFIGURATION_TYPE;
    const VERSION: u32 = 1;
    const REQUIRES_APPROVAL: bool = true;
    type Config = PluginRunConfigManifest;
    type Input = PluginRunConfigInput;
    type Output = PluginRunConfigOutput;

    fn parse_config(_version: u32, config: &Value) -> Result<Self::Config, String> {
        let parsed: PluginRunConfigManifest =
            serde_json::from_value(config.clone()).map_err(|err| err.to_string())?;
        if !safe_token(&parsed.title, 128) {
            return Err("run.configurationType requires a non-empty title".into());
        }
        if !parsed.type_id.is_empty() && !safe_token(&parsed.type_id, 128) {
            return Err("run.configurationType type_id contains invalid characters".into());
        }
        for field in &parsed.fields {
            if !safe_token(&field.key, 64)
                || field
                    .key
                    .chars()
                    .any(|c| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
            {
                return Err(format!("Invalid plugin field key '{}'", field.key));
            }
        }
        Ok(parsed)
    }
}

/// Enumerate all valid, enabled, and permission-granted `run.configurationType` definitions.
pub fn run_configuration_types(catalog: &Catalog) -> Vec<PluginRunConfigurationType> {
    let mut specs = Vec::new();
    for ext in &catalog.extensions {
        if ext.point != POINT_RUN_CONFIGURATION_TYPE
            || ext.version != 1
            || !catalog.has_permission(
                &ext.plugin_id,
                &format!("extension.{POINT_RUN_CONFIGURATION_TYPE}"),
            )
        {
            continue;
        }
        let Ok(manifest) = RunConfigurationTypePoint::parse_config(ext.version, &ext.config) else {
            continue;
        };
        let type_id = if manifest.type_id.trim().is_empty() {
            ext.id.clone()
        } else {
            manifest.type_id.clone()
        };
        specs.push(PluginRunConfigurationType {
            id: ext.id.clone(),
            plugin_id: ext.plugin_id.clone(),
            type_id,
            title: manifest.title,
            description: manifest.description,
            supports_debug: manifest.supports_debug,
            runnable_kinds: manifest.runnable_kinds,
            fields: manifest.fields,
            default_args: manifest.default_args,
            default_before_launch: manifest.default_before_launch,
            command: manifest.command,
            executable: ext.executable,
            timeout_ms: manifest
                .timeout_ms
                .unwrap_or(30_000)
                .clamp(MIN_PRE_HOOK_TIMEOUT_MS, 120_000),
        });
    }
    specs.sort_by(|a, b| a.plugin_id.cmp(&b.plugin_id).then(a.id.cmp(&b.id)));
    specs
}

/// Find an active `run.configurationType` matching either its `id` or `type_id`.
pub fn find_run_configuration_type(
    catalog: &Catalog,
    type_id: &str,
) -> Option<PluginRunConfigurationType> {
    let needle = type_id.trim();
    if needle.is_empty() {
        return None;
    }
    run_configuration_types(catalog)
        .into_iter()
        .find(|spec| spec.id == needle || spec.type_id == needle)
}

// ---------------------------------------------------------------------------
// 2. Bounded Pre-Lifecycle Interception Hooks (`willSave`, `build.before`, `vcs.preCommit`)
// ---------------------------------------------------------------------------

/// One zero-based line/column text replacement suggested by `document.willSave`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WillSaveEdit {
    pub start_line: u32,
    pub start_col: u32,
    pub end_line: u32,
    pub end_col: u32,
    pub new_text: String,
}

/// Payload passed to `document.willSave` interceptors.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WillSaveInput {
    pub path: String,
    pub language: String,
    pub text: String,
    pub reason: String,
}

/// Response returned by a `document.willSave` interceptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WillSaveOutput {
    pub allow: bool,
    pub reason: Option<String>,
    pub warnings: Vec<String>,
    pub updated_text: Option<String>,
    pub edits: Vec<WillSaveEdit>,
}

impl Default for WillSaveOutput {
    fn default() -> Self {
        Self {
            allow: true,
            reason: None,
            warnings: Vec::new(),
            updated_text: None,
            edits: Vec::new(),
        }
    }
}

/// Aggregated result of running all active `document.willSave` hooks.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WillSaveOutcome {
    pub allowed: bool,
    pub blocked_by: Option<String>,
    pub reason: Option<String>,
    pub warnings: Vec<String>,
    pub text: String,
    pub modified: bool,
    pub timed_out: Vec<String>,
}

/// Payload passed to `build.before` interceptors.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BuildBeforeInput {
    pub operation: String,
    pub module_name: String,
    pub product_name: String,
    pub target_name: String,
    pub build_mode: String,
    pub target: String,
    pub workspace_root: String,
}

/// Payload passed to `vcs.preCommit` interceptors.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct VcsPreCommitInput {
    pub workspace_root: String,
    pub message: String,
    pub files: Vec<String>,
    pub amend: bool,
}

/// Response returned by `build.before` or `vcs.preCommit` interceptors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreHookDecision {
    pub allow: bool,
    pub reason: Option<String>,
    pub warnings: Vec<String>,
}

impl Default for PreHookDecision {
    fn default() -> Self {
        Self {
            allow: true,
            reason: None,
            warnings: Vec::new(),
        }
    }
}

/// Aggregated outcome of running `build.before` or `vcs.preCommit` hooks.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PreHookOutcome {
    pub allowed: bool,
    pub blocked_by: Option<String>,
    pub reason: Option<String>,
    pub warnings: Vec<String>,
    pub timed_out: Vec<String>,
}

fn line_col_to_byte_offset(text: &str, target_line: u32, target_col: u32) -> Option<usize> {
    let mut line = 0u32;
    let mut line_start = 0usize;
    if target_line > 0 {
        for (idx, ch) in text.char_indices() {
            if ch == '\n' {
                line += 1;
                if line == target_line {
                    line_start = idx + 1;
                    break;
                }
            }
        }
        if line != target_line {
            return None;
        }
    }
    let slice = &text[line_start..];
    let line_end = slice.find('\n').unwrap_or(slice.len());
    let mut col = 0u32;
    for (rel, ch) in slice[..line_end].char_indices() {
        if col == target_col {
            return Some(line_start + rel);
        }
        col += ch.len_utf16() as u32;
        if col > target_col {
            return None;
        }
    }
    if col == target_col {
        Some(line_start + line_end)
    } else {
        None
    }
}

fn apply_will_save_edits(text: &str, edits: &[WillSaveEdit]) -> Result<String, String> {
    if edits.is_empty() {
        return Ok(text.to_owned());
    }
    let mut resolved = Vec::with_capacity(edits.len());
    for edit in edits {
        let start = line_col_to_byte_offset(text, edit.start_line, edit.start_col)
            .ok_or_else(|| format!("Invalid edit start {}:{}", edit.start_line, edit.start_col))?;
        let end = line_col_to_byte_offset(text, edit.end_line, edit.end_col)
            .ok_or_else(|| format!("Invalid edit end {}:{}", edit.end_line, edit.end_col))?;
        if end < start {
            return Err("Edit end precedes start".into());
        }
        resolved.push((start, end, edit.new_text.as_str()));
    }
    resolved.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let mut prev_start = usize::MAX;
    let mut out = text.to_owned();
    for (start, end, replacement) in resolved {
        if end > prev_start {
            return Err("Overlapping document.willSave edits".into());
        }
        prev_start = start;
        out.replace_range(start..end, replacement);
        if out.len() > MAX_HOOK_TEXT_BYTES {
            return Err("document.willSave output exceeds 512 KiB".into());
        }
    }
    Ok(out)
}

/// Borrowed or shared handle to a `PluginService` implementation.
///
/// Passing `Arc<dyn PluginService>` (or `&Arc<dyn PluginService>`) allows
/// [`invoke_with_timeout`] to run on a detached worker thread and return at the
/// configured deadline without blocking for a hung guest thread to join.
#[derive(Clone)]
pub enum PluginTarget<'a> {
    Borrowed(&'a dyn PluginService),
    Shared(std::sync::Arc<dyn PluginService>),
}

impl<'a> PluginTarget<'a> {
    fn catalog(&self) -> std::sync::Arc<Catalog> {
        match self {
            Self::Borrowed(service) => service.catalog(),
            Self::Shared(service) => service.catalog(),
        }
    }

    fn as_service(&self) -> &dyn PluginService {
        match self {
            Self::Borrowed(service) => *service,
            Self::Shared(service) => service.as_ref(),
        }
    }
}

impl<'a> From<&'a dyn PluginService> for PluginTarget<'a> {
    fn from(service: &'a dyn PluginService) -> Self {
        Self::Borrowed(service)
    }
}

impl<'a, T: PluginService> From<&'a T> for PluginTarget<'a> {
    fn from(service: &'a T) -> Self {
        Self::Borrowed(service)
    }
}

impl<'a> From<std::sync::Arc<dyn PluginService>> for PluginTarget<'a> {
    fn from(service: std::sync::Arc<dyn PluginService>) -> Self {
        Self::Shared(service)
    }
}

impl<'a> From<&'a std::sync::Arc<dyn PluginService>> for PluginTarget<'a> {
    fn from(service: &'a std::sync::Arc<dyn PluginService>) -> Self {
        Self::Shared(std::sync::Arc::clone(service))
    }
}

/// Dispatch a request against a `PluginTarget` with bounded wall-clock timeout.
fn invoke_target_request(
    target: &PluginTarget<'_>,
    req: Request,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
    label: &str,
    background: bool,
) -> Result<Value, String> {
    match target {
        PluginTarget::Borrowed(service) => {
            invoke_scoped_request(*service, req, timeout, cancel, label, background)
        }
        PluginTarget::Shared(service) => {
            let generation = req.generation;
            let svc = std::sync::Arc::clone(service);
            let data = invoke_with_timeout(timeout, cancel, label, move || {
                let res = if background {
                    svc.invoke_background(req)
                } else {
                    svc.invoke(req)
                };
                res.map(|reply| reply.data)
            })?;
            if service.catalog().generation != generation {
                return Err(format!("{label} stale catalog generation"));
            }
            Ok(data)
        }
    }
}

/// Shared bounded scoped channel executor for invoking `&dyn PluginService` with
/// wall-clock timeout and cancellation polling.
fn invoke_scoped_request(
    service: &dyn PluginService,
    req: Request,
    timeout: Duration,
    cancel: Option<&AtomicBool>,
    label: &str,
    background: bool,
) -> Result<Value, String> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        return Err(format!("{label} cancelled"));
    }
    let generation = req.generation;
    let thread_name = format!(
        "hook-{}",
        label
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .take(24)
            .collect::<String>()
    );
    std::thread::scope(|scope| {
        let (tx, rx) = mpsc::sync_channel::<Result<Value, String>>(1);
        std::thread::Builder::new()
            .name(thread_name)
            .spawn_scoped(scope, move || {
                let res = if background {
                    service.invoke_background(req)
                } else {
                    service.invoke(req)
                };
                let _ = tx.send(res.map(|reply| reply.data));
            })
            .map_err(|err| format!("{label} spawn failed: {err}"))?;
        let deadline = Instant::now() + timeout;
        loop {
            if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
                return Err(format!("{label} cancelled"));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(format!(
                    "{label} timed out after {} ms",
                    timeout.as_millis()
                ));
            }
            match rx.recv_timeout((deadline - now).min(Duration::from_millis(25))) {
                Ok(result) => {
                    if service.catalog().generation != generation {
                        return Err(format!("{label} stale catalog generation"));
                    }
                    return result;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(format!("{label} disconnected"));
                }
            }
        }
    })
}

fn run_single_pre_hook(
    service: &PluginTarget<'_>,
    ext: &Extension,
    generation: u64,
    event: &str,
    target: String,
    payload: Value,
    cancel: Option<&AtomicBool>,
) -> Result<Value, String> {
    let timeout = Duration::from_millis(extension_timeout_ms(ext, DEFAULT_PRE_HOOK_TIMEOUT_MS));
    let data = if ext.point == POINT_IDE_EVENTS {
        let mut map = match payload {
            Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };
        map.insert("point".into(), Value::String(POINT_IDE_EVENTS.into()));
        map.insert("event".into(), Value::String(event.into()));
        Value::Object(map)
    } else {
        payload
    };
    let req = Request {
        generation,
        kind: "extension".into(),
        command: ext.id.clone(),
        target,
        data,
        ..Request::default()
    };
    let label = format!("{event} ({})", ext.id);
    invoke_target_request(service, req, timeout, cancel, &label, false)
}

/// Run all authorized `document.willSave` pre-save hooks on buffer text before writing to disk.
pub fn invoke_document_will_save<'a>(
    service: impl Into<PluginTarget<'a>>,
    input: WillSaveInput,
    cancel: Option<&AtomicBool>,
) -> WillSaveOutcome {
    let service = service.into();
    let mut outcome = WillSaveOutcome {
        allowed: true,
        text: input.text.clone(),
        ..Default::default()
    };
    if input.text.len() > MAX_HOOK_TEXT_BYTES {
        outcome
            .warnings
            .push("document.willSave skipped: buffer exceeds 512 KiB".into());
        return outcome;
    }
    let catalog = service.catalog();
    let hooks = subscribed_pre_hook_extensions(&catalog, EVENT_DOCUMENT_WILL_SAVE);
    for ext in hooks {
        if !catalog.has_permission(&ext.plugin_id, "editor.read-document") {
            continue;
        }
        let mut hook_input = input.clone();
        hook_input.text = outcome.text.clone();
        let Ok(payload) = serde_json::to_value(&hook_input) else {
            continue;
        };
        let target = std::path::Path::new(&input.path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned();
        match run_single_pre_hook(
            &service,
            ext,
            catalog.generation,
            EVENT_DOCUMENT_WILL_SAVE,
            target,
            payload,
            cancel,
        ) {
            Ok(raw) => {
                let parsed: WillSaveOutput = match serde_json::from_value(raw) {
                    Ok(v) => v,
                    Err(err) => {
                        outcome.allowed = false;
                        outcome.blocked_by = Some(ext.id.clone());
                        outcome.reason = Some(format!(
                            "Invalid document.willSave response from {}: {err}",
                            ext.id
                        ));
                        return outcome;
                    }
                };
                outcome.warnings.extend(parsed.warnings);
                if !parsed.allow {
                    outcome.allowed = false;
                    outcome.blocked_by = Some(ext.id.clone());
                    outcome.reason = Some(
                        parsed
                            .reason
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| format!("Save blocked by {}", ext.id)),
                    );
                    return outcome;
                }
                let wants_edit = parsed.updated_text.is_some() || !parsed.edits.is_empty();
                if wants_edit && !catalog.has_permission(&ext.plugin_id, "editor.edit-document") {
                    outcome.allowed = false;
                    outcome.blocked_by = Some(ext.id.clone());
                    outcome.reason = Some(format!(
                        "{} attempted a pre-save edit without editor.edit-document permission",
                        ext.id
                    ));
                    return outcome;
                }
                if let Some(next_text) = parsed.updated_text {
                    if next_text.len() > MAX_HOOK_TEXT_BYTES {
                        outcome.allowed = false;
                        outcome.blocked_by = Some(ext.id.clone());
                        outcome.reason =
                            Some("document.willSave updated_text exceeds 512 KiB".into());
                        return outcome;
                    }
                    if next_text != outcome.text {
                        outcome.text = next_text;
                        outcome.modified = true;
                    }
                } else if !parsed.edits.is_empty() {
                    match apply_will_save_edits(&outcome.text, &parsed.edits) {
                        Ok(next_text) => {
                            if next_text != outcome.text {
                                outcome.text = next_text;
                                outcome.modified = true;
                            }
                        }
                        Err(err) => {
                            outcome.allowed = false;
                            outcome.blocked_by = Some(ext.id.clone());
                            outcome.reason = Some(err);
                            return outcome;
                        }
                    }
                }
            }
            Err(err) => {
                let timed = err.contains("timed out");
                if timed {
                    outcome.timed_out.push(ext.id.clone());
                }
                if timed && extension_fail_open(ext) {
                    outcome.warnings.push(err);
                } else {
                    outcome.allowed = false;
                    outcome.blocked_by = Some(ext.id.clone());
                    outcome.reason = Some(err);
                    return outcome;
                }
            }
        }
    }
    outcome
}

fn run_decision_pre_hooks<P>(
    service: &PluginTarget<'_>,
    event: &str,
    payload: &P,
    target: &str,
    cancel: Option<&AtomicBool>,
) -> PreHookOutcome
where
    P: Serialize,
{
    let mut outcome = PreHookOutcome {
        allowed: true,
        ..Default::default()
    };
    let catalog = service.catalog();
    let hooks = subscribed_pre_hook_extensions(&catalog, event);
    if hooks.is_empty() {
        return outcome;
    }
    let Ok(payload_json) = serde_json::to_value(payload) else {
        outcome.allowed = false;
        outcome.reason = Some(format!("Failed to serialize {event} payload"));
        return outcome;
    };
    for ext in hooks {
        match run_single_pre_hook(
            service,
            ext,
            catalog.generation,
            event,
            target.to_owned(),
            payload_json.clone(),
            cancel,
        ) {
            Ok(raw) => {
                let parsed: PreHookDecision = match serde_json::from_value(raw) {
                    Ok(v) => v,
                    Err(err) => {
                        outcome.allowed = false;
                        outcome.blocked_by = Some(ext.id.clone());
                        outcome.reason =
                            Some(format!("Invalid {event} response from {}: {err}", ext.id));
                        return outcome;
                    }
                };
                outcome.warnings.extend(parsed.warnings);
                if !parsed.allow {
                    outcome.allowed = false;
                    outcome.blocked_by = Some(ext.id.clone());
                    outcome.reason = Some(
                        parsed
                            .reason
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| format!("{event} blocked by {}", ext.id)),
                    );
                    return outcome;
                }
            }
            Err(err) => {
                let timed = err.contains("timed out");
                if timed {
                    outcome.timed_out.push(ext.id.clone());
                }
                if timed && extension_fail_open(ext) {
                    outcome.warnings.push(err);
                } else {
                    outcome.allowed = false;
                    outcome.blocked_by = Some(ext.id.clone());
                    outcome.reason = Some(err);
                    return outcome;
                }
            }
        }
    }
    outcome
}

/// Run all authorized `build.before` pre-build checks with bounded timeout protection.
pub fn invoke_build_before<'a>(
    service: impl Into<PluginTarget<'a>>,
    input: &BuildBeforeInput,
    cancel: Option<&AtomicBool>,
) -> PreHookOutcome {
    let service = service.into();
    run_decision_pre_hooks(
        &service,
        EVENT_BUILD_BEFORE,
        input,
        &input.module_name,
        cancel,
    )
}

/// Run all authorized `vcs.preCommit` compliance checks with bounded timeout protection.
pub fn invoke_vcs_pre_commit<'a>(
    service: impl Into<PluginTarget<'a>>,
    input: &VcsPreCommitInput,
    cancel: Option<&AtomicBool>,
) -> PreHookOutcome {
    let service = service.into();
    let mut sanitized = input.clone();
    sanitized.files.retain(|path| valid_path(path));
    run_decision_pre_hooks(&service, EVENT_VCS_PRE_COMMIT, &sanitized, "", cancel)
}

// ---------------------------------------------------------------------------
// 3. `device.inspectorAction` — HarmonyOS Device / ArkUI Inspector Actions
// ---------------------------------------------------------------------------

/// Manifest descriptor for `device.inspectorAction`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceInspectorActionManifest {
    pub title: String,
    pub description: String,
    pub widget_types: Vec<String>,
    pub requires_selected_node: bool,
    pub status_badge: String,
    pub timeout_ms: Option<u64>,
}

/// Normalized host descriptor for an authorized `device.inspectorAction`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DeviceInspectorActionSpec {
    pub id: String,
    pub plugin_id: String,
    pub title: String,
    pub description: String,
    pub widget_types: Vec<String>,
    pub requires_selected_node: bool,
    pub status_badge: String,
    pub executable: bool,
    pub timeout_ms: u64,
}

impl DeviceInspectorActionSpec {
    pub fn matches_widget(&self, widget_type: &str) -> bool {
        self.widget_types.is_empty()
            || self
                .widget_types
                .iter()
                .any(|w| w.eq_ignore_ascii_case(widget_type.trim()))
    }
}

/// Snapshot node subset forwarded to `device.inspectorAction`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceInspectorNodePayload {
    pub id: String,
    pub widget_type: String,
    pub text: String,
    pub bounds: String,
    pub visible: bool,
    pub clickable: bool,
    pub depth: usize,
    pub attributes: Vec<(String, String)>,
}

/// Input payload sent to `device.inspectorAction`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DeviceInspectorActionInput {
    pub action_id: String,
    pub device_id: String,
    pub window_id: Option<u64>,
    pub screen_width: u32,
    pub screen_height: u32,
    pub node_count: usize,
    pub selected_node: Option<DeviceInspectorNodePayload>,
}

/// Structured output returned by `device.inspectorAction`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceInspectorActionOutput {
    pub summary: String,
    pub status_badge: Option<String>,
    pub highlights: Vec<String>,
    pub attributes: Vec<(String, String)>,
    pub warnings: Vec<String>,
}

/// Persisted / displayed decoration attached to a `UiInspectorSnapshot`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginDeviceDecoration {
    pub action_id: String,
    pub plugin_id: String,
    pub title: String,
    pub status_badge: Option<String>,
    pub summary: String,
    pub highlights: Vec<String>,
    pub attributes: Vec<(String, String)>,
    pub warnings: Vec<String>,
}

pub struct DeviceInspectorActionPoint;

impl ExtensionPoint for DeviceInspectorActionPoint {
    const ID: &'static str = POINT_DEVICE_INSPECTOR_ACTION;
    const VERSION: u32 = 1;
    const REQUIRES_APPROVAL: bool = true;
    type Config = DeviceInspectorActionManifest;
    type Input = DeviceInspectorActionInput;
    type Output = DeviceInspectorActionOutput;

    fn parse_config(_version: u32, config: &Value) -> Result<Self::Config, String> {
        let parsed: DeviceInspectorActionManifest =
            serde_json::from_value(config.clone()).map_err(|err| err.to_string())?;
        if !safe_token(&parsed.title, 128) {
            return Err("device.inspectorAction requires a non-empty title".into());
        }
        Ok(parsed)
    }
}

pub fn device_inspector_actions(catalog: &Catalog) -> Vec<DeviceInspectorActionSpec> {
    let mut actions = Vec::new();
    for ext in &catalog.extensions {
        if ext.point != POINT_DEVICE_INSPECTOR_ACTION
            || ext.version != 1
            || !catalog.has_permission(
                &ext.plugin_id,
                &format!("extension.{POINT_DEVICE_INSPECTOR_ACTION}"),
            )
        {
            continue;
        }
        let Ok(manifest) = DeviceInspectorActionPoint::parse_config(ext.version, &ext.config)
        else {
            continue;
        };
        actions.push(DeviceInspectorActionSpec {
            id: ext.id.clone(),
            plugin_id: ext.plugin_id.clone(),
            title: manifest.title,
            description: manifest.description,
            widget_types: manifest.widget_types,
            requires_selected_node: manifest.requires_selected_node,
            status_badge: manifest.status_badge,
            executable: ext.executable,
            timeout_ms: clamp_hook_timeout_ms(manifest.timeout_ms),
        });
    }
    actions.sort_by(|a, b| a.plugin_id.cmp(&b.plugin_id).then(a.id.cmp(&b.id)));
    actions
}

// ---------------------------------------------------------------------------
// 4. `profiler.analyzer` — HarmonyOS Performance Sample & Timeline Analyzer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfilerAnalyzerManifest {
    pub title: String,
    pub description: String,
    pub lane_title: String,
    pub sample_kinds: Vec<String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ProfilerAnalyzerSpec {
    pub id: String,
    pub plugin_id: String,
    pub title: String,
    pub description: String,
    pub lane_title: String,
    pub sample_kinds: Vec<String>,
    pub executable: bool,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfilerHotspotPayload {
    pub symbol: String,
    pub module_name: String,
    pub self_ms: f64,
    pub total_ms: f64,
    pub percent: f32,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfilerAnalyzerInput {
    pub device_id: String,
    pub sample_kind: String,
    pub duration_ms: u64,
    pub memory_mb: f64,
    pub hotspots: Vec<ProfilerHotspotPayload>,
    pub span_count: usize,
    pub frame_count: usize,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginProfilerPoint {
    pub elapsed_ms: u64,
    pub label: String,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginProfilerFinding {
    pub severity: String,
    pub title: String,
    pub detail: String,
    pub symbol: Option<String>,
    pub duration_ms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfilerAnalyzerOutput {
    pub summary: String,
    pub lane_name: Option<String>,
    pub points: Vec<PluginProfilerPoint>,
    pub findings: Vec<PluginProfilerFinding>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginProfilerAnalysis {
    pub analyzer_id: String,
    pub plugin_id: String,
    pub title: String,
    pub lane_name: String,
    pub summary: String,
    pub points: Vec<PluginProfilerPoint>,
    pub findings: Vec<PluginProfilerFinding>,
}

pub struct ProfilerAnalyzerPoint;

impl ExtensionPoint for ProfilerAnalyzerPoint {
    const ID: &'static str = POINT_PROFILER_ANALYZER;
    const VERSION: u32 = 1;
    const REQUIRES_APPROVAL: bool = true;
    type Config = ProfilerAnalyzerManifest;
    type Input = ProfilerAnalyzerInput;
    type Output = ProfilerAnalyzerOutput;

    fn parse_config(_version: u32, config: &Value) -> Result<Self::Config, String> {
        let parsed: ProfilerAnalyzerManifest =
            serde_json::from_value(config.clone()).map_err(|err| err.to_string())?;
        if !safe_token(&parsed.title, 128) {
            return Err("profiler.analyzer requires a non-empty title".into());
        }
        Ok(parsed)
    }
}

pub fn profiler_analyzers(catalog: &Catalog) -> Vec<ProfilerAnalyzerSpec> {
    let mut specs = Vec::new();
    for ext in &catalog.extensions {
        if ext.point != POINT_PROFILER_ANALYZER
            || ext.version != 1
            || !catalog.has_permission(
                &ext.plugin_id,
                &format!("extension.{POINT_PROFILER_ANALYZER}"),
            )
        {
            continue;
        }
        let Ok(manifest) = ProfilerAnalyzerPoint::parse_config(ext.version, &ext.config) else {
            continue;
        };
        let lane_title = if manifest.lane_title.trim().is_empty() {
            manifest.title.clone()
        } else {
            manifest.lane_title
        };
        specs.push(ProfilerAnalyzerSpec {
            id: ext.id.clone(),
            plugin_id: ext.plugin_id.clone(),
            title: manifest.title,
            description: manifest.description,
            lane_title,
            sample_kinds: manifest.sample_kinds,
            executable: ext.executable,
            timeout_ms: clamp_hook_timeout_ms(manifest.timeout_ms),
        });
    }
    specs.sort_by(|a, b| a.plugin_id.cmp(&b.plugin_id).then(a.id.cmp(&b.id)));
    specs
}

// ---------------------------------------------------------------------------
// 5. `preview.inspectorExtension` — ArkUI Preview Component Inspector Augmenter
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewExtensionManifest {
    pub title: String,
    pub description: String,
    pub component_kinds: Vec<String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PreviewExtensionSpec {
    pub id: String,
    pub plugin_id: String,
    pub title: String,
    pub description: String,
    pub component_kinds: Vec<String>,
    pub executable: bool,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewInspectorNodeSummary {
    pub kind: String,
    pub label: String,
    pub depth: usize,
    pub props: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PreviewInspectorInput {
    pub entry_file: String,
    pub component_name: String,
    pub state_vars: Vec<(String, String)>,
    pub nodes: Vec<PreviewInspectorNodeSummary>,
    pub selected_node: Option<PreviewInspectorNodeSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewInspectorDiagnostic {
    pub component: String,
    pub severity: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewInspectorOutput {
    pub summary: String,
    pub properties: Vec<(String, String)>,
    pub diagnostics: Vec<PreviewInspectorDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginPreviewInspection {
    pub extension_id: String,
    pub plugin_id: String,
    pub title: String,
    pub summary: String,
    pub properties: Vec<(String, String)>,
    pub diagnostics: Vec<PreviewInspectorDiagnostic>,
}

pub struct PreviewInspectorExtensionPoint;

impl ExtensionPoint for PreviewInspectorExtensionPoint {
    const ID: &'static str = POINT_PREVIEW_INSPECTOR_EXTENSION;
    const VERSION: u32 = 1;
    const REQUIRES_APPROVAL: bool = true;
    type Config = PreviewExtensionManifest;
    type Input = PreviewInspectorInput;
    type Output = PreviewInspectorOutput;

    fn parse_config(_version: u32, config: &Value) -> Result<Self::Config, String> {
        let parsed: PreviewExtensionManifest =
            serde_json::from_value(config.clone()).map_err(|err| err.to_string())?;
        if !safe_token(&parsed.title, 128) {
            return Err("preview.inspectorExtension requires a non-empty title".into());
        }
        Ok(parsed)
    }
}

pub fn preview_inspector_extensions(catalog: &Catalog) -> Vec<PreviewExtensionSpec> {
    let mut specs = Vec::new();
    for ext in &catalog.extensions {
        if ext.point != POINT_PREVIEW_INSPECTOR_EXTENSION
            || ext.version != 1
            || !catalog.has_permission(
                &ext.plugin_id,
                &format!("extension.{POINT_PREVIEW_INSPECTOR_EXTENSION}"),
            )
        {
            continue;
        }
        let Ok(manifest) = PreviewInspectorExtensionPoint::parse_config(ext.version, &ext.config)
        else {
            continue;
        };
        specs.push(PreviewExtensionSpec {
            id: ext.id.clone(),
            plugin_id: ext.plugin_id.clone(),
            title: manifest.title,
            description: manifest.description,
            component_kinds: manifest.component_kinds,
            executable: ext.executable,
            timeout_ms: clamp_hook_timeout_ms(manifest.timeout_ms),
        });
    }
    specs.sort_by(|a, b| a.plugin_id.cmp(&b.plugin_id).then(a.id.cmp(&b.id)));
    specs
}

// ---------------------------------------------------------------------------
// 6. `ai.inlineCompletion`, `ai.contextProvider`, `ai.tool`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AiInlineCompletionManifest {
    pub title: String,
    pub languages: Vec<String>,
    pub priority: i32,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AiInlineCompletionSpec {
    pub id: String,
    pub plugin_id: String,
    pub title: String,
    pub languages: Vec<String>,
    pub priority: i32,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AiInlineCompletionInput {
    pub file_path: String,
    pub language: String,
    pub prefix: String,
    pub suffix: String,
    pub line: u32,
    pub column: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AiInlineCompletionOutput {
    pub completion: String,
    pub items: Vec<String>,
    pub provider: String,
}

pub struct AiInlineCompletionPoint;

impl ExtensionPoint for AiInlineCompletionPoint {
    const ID: &'static str = POINT_AI_INLINE_COMPLETION;
    const VERSION: u32 = 1;
    const REQUIRES_APPROVAL: bool = true;
    type Config = AiInlineCompletionManifest;
    type Input = AiInlineCompletionInput;
    type Output = AiInlineCompletionOutput;
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AiContextProviderManifest {
    pub title: String,
    pub description: String,
    pub tasks: Vec<String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AiContextProviderInput {
    pub prompt: String,
    pub task: String,
    pub file_path: Option<String>,
    pub code: Option<String>,
    pub query: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AiContextSnippet {
    pub title: String,
    pub content: String,
    pub source: String,
    pub relevance: f32,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AiContextProviderOutput {
    pub snippets: Vec<AiContextSnippet>,
}

pub struct AiContextProviderPoint;

impl ExtensionPoint for AiContextProviderPoint {
    const ID: &'static str = POINT_AI_CONTEXT_PROVIDER;
    const VERSION: u32 = 1;
    const REQUIRES_APPROVAL: bool = true;
    type Config = AiContextProviderManifest;
    type Input = AiContextProviderInput;
    type Output = AiContextProviderOutput;
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AiToolManifest {
    pub name: String,
    pub description: String,
    pub parameters_schema: Value,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AiToolSpec {
    pub id: String,
    pub plugin_id: String,
    pub name: String,
    pub description: String,
    pub parameters_schema: Value,
    pub executable: bool,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AiToolInput {
    pub tool_name: String,
    pub arguments: Value,
    pub workspace_root: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AiToolOutput {
    pub content: String,
    pub is_error: bool,
}

pub struct AiToolPoint;

impl ExtensionPoint for AiToolPoint {
    const ID: &'static str = POINT_AI_TOOL;
    const VERSION: u32 = 1;
    const REQUIRES_APPROVAL: bool = true;
    type Config = AiToolManifest;
    type Input = AiToolInput;
    type Output = AiToolOutput;

    fn parse_config(_version: u32, config: &Value) -> Result<Self::Config, String> {
        let parsed: AiToolManifest =
            serde_json::from_value(config.clone()).map_err(|err| err.to_string())?;
        if !safe_token(&parsed.description, 512) {
            return Err("ai.tool requires a non-empty description".into());
        }
        Ok(parsed)
    }
}

/// Enumerate authorized `ai.inlineCompletion` providers ordered by priority descending.
pub fn ai_inline_completion_providers(catalog: &Catalog) -> Vec<AiInlineCompletionSpec> {
    let mut list = Vec::new();
    for ext in &catalog.extensions {
        if ext.point != POINT_AI_INLINE_COMPLETION
            || ext.version != 1
            || !ext.executable
            || !catalog.has_permission(
                &ext.plugin_id,
                &format!("extension.{POINT_AI_INLINE_COMPLETION}"),
            )
            || !catalog.has_permission(&ext.plugin_id, "editor.read-document")
        {
            continue;
        }
        let manifest: AiInlineCompletionManifest =
            serde_json::from_value(ext.config.clone()).unwrap_or_default();
        list.push(AiInlineCompletionSpec {
            id: ext.id.clone(),
            plugin_id: ext.plugin_id.clone(),
            title: manifest.title,
            languages: manifest.languages,
            priority: manifest.priority,
            timeout_ms: clamp_hook_timeout_ms(manifest.timeout_ms),
        });
    }
    list.sort_by(|a, b| {
        b.priority
            .cmp(&a.priority)
            .then(a.plugin_id.cmp(&b.plugin_id))
            .then(a.id.cmp(&b.id))
    });
    list
}

/// Enumerate authorized `ai.tool` contributions.
pub fn ai_tools(catalog: &Catalog) -> Vec<AiToolSpec> {
    let mut tools = Vec::new();
    for ext in &catalog.extensions {
        if ext.point != POINT_AI_TOOL
            || ext.version != 1
            || !catalog.has_permission(&ext.plugin_id, &format!("extension.{POINT_AI_TOOL}"))
        {
            continue;
        }
        let Ok(manifest) = AiToolPoint::parse_config(ext.version, &ext.config) else {
            continue;
        };
        let name = if manifest.name.trim().is_empty() {
            ext.id.clone()
        } else {
            manifest.name
        };
        tools.push(AiToolSpec {
            id: ext.id.clone(),
            plugin_id: ext.plugin_id.clone(),
            name,
            description: manifest.description,
            parameters_schema: manifest.parameters_schema,
            executable: ext.executable,
            timeout_ms: clamp_hook_timeout_ms(manifest.timeout_ms),
        });
    }
    tools.sort_by(|a, b| a.plugin_id.cmp(&b.plugin_id).then(a.id.cmp(&b.id)));
    tools
}

/// Invoke `ai.inlineCompletion` providers until the highest-priority provider returns text.
pub fn invoke_ai_inline_completion<'a>(
    service: impl Into<PluginTarget<'a>>,
    input: &AiInlineCompletionInput,
    cancel: Option<&AtomicBool>,
) -> Result<Option<AiInlineCompletionOutput>, String> {
    if input.prefix.len() + input.suffix.len() > MAX_HOOK_TEXT_BYTES {
        return Ok(None);
    }
    let service = service.into();
    let catalog = service.catalog();
    let lang = input.language.trim().to_ascii_lowercase();
    for spec in ai_inline_completion_providers(&catalog) {
        if !spec.languages.is_empty()
            && !spec
                .languages
                .iter()
                .any(|l| l.eq_ignore_ascii_case(&lang) || l == "*")
        {
            continue;
        }
        let Ok(data) = serde_json::to_value(input) else {
            continue;
        };
        let req = Request {
            generation: catalog.generation,
            kind: "extension".into(),
            command: spec.id.clone(),
            language: input.language.clone(),
            target: std::path::Path::new(&input.file_path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_owned(),
            data,
            ..Request::default()
        };
        let label = format!("ai.inlineCompletion ({})", spec.id);
        match invoke_target_request(
            &service,
            req,
            Duration::from_millis(spec.timeout_ms),
            cancel,
            &label,
            false,
        ) {
            Ok(raw) => {
                let mut parsed: AiInlineCompletionOutput =
                    serde_json::from_value(raw).map_err(|err| err.to_string())?;
                if parsed.completion.is_empty()
                    && let Some(first) = parsed.items.first()
                {
                    parsed.completion = first.clone();
                }
                if !parsed.completion.trim().is_empty() {
                    if parsed.provider.is_empty() {
                        parsed.provider = spec.id;
                    }
                    return Ok(Some(parsed));
                }
            }
            Err(err) if err.contains("cancelled") => return Err(err),
            Err(_) => continue,
        }
    }
    Ok(None)
}

/// Collect supplemental context snippets from all authorized `ai.contextProvider` plugins.
pub fn collect_ai_context<'a>(
    service: impl Into<PluginTarget<'a>>,
    input: &AiContextProviderInput,
    cancel: Option<&AtomicBool>,
) -> Vec<AiContextSnippet> {
    let service = service.into();
    let binding = AiContextProviderPoint::bind(service.as_service());
    let mut snippets = Vec::new();
    let catalog = service.catalog();
    let includes_source = input
        .code
        .as_deref()
        .is_some_and(|code| !code.trim().is_empty())
        || input
            .file_path
            .as_deref()
            .is_some_and(|path| !path.trim().is_empty());
    for provider in binding.providers() {
        if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
            break;
        }
        if !provider.executable {
            continue;
        }
        let Ok(cfg) = &provider.config else {
            continue;
        };
        if !cfg.tasks.is_empty() && !cfg.tasks.iter().any(|t| t == &input.task || t == "*") {
            continue;
        }
        let can_read_doc = catalog.has_permission(&provider.plugin_id, "editor.read-document");
        let mut scoped_input = input.clone();
        if includes_source && !can_read_doc {
            scoped_input.code = None;
            scoped_input.file_path = None;
        }
        let Ok(data) = serde_json::to_value(&scoped_input) else {
            continue;
        };
        let req = Request {
            generation: catalog.generation,
            kind: "extension".into(),
            command: provider.id.clone(),
            data,
            ..Request::default()
        };
        let timeout = Duration::from_millis(clamp_hook_timeout_ms(cfg.timeout_ms));
        let Ok(raw) = invoke_target_request(
            &service,
            req,
            timeout,
            cancel,
            &format!("ai.contextProvider ({})", provider.id),
            false,
        ) else {
            continue;
        };
        let Ok(out) = serde_json::from_value::<AiContextProviderOutput>(raw) else {
            continue;
        };
        for mut snippet in out.snippets {
            if !snippet.content.trim().is_empty()
                && safe_optional_text(&snippet.content, MAX_HOOK_TEXT_BYTES)
            {
                if snippet.source.is_empty() {
                    snippet.source = provider.id.clone();
                }
                snippets.push(snippet);
            }
        }
    }
    snippets.sort_by(|a, b| {
        b.relevance
            .partial_cmp(&a.relevance)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.title.cmp(&b.title))
    });
    snippets
}

/// Invoke a specific `ai.tool` plugin with bounded timeout protection.
pub fn invoke_ai_tool<'a>(
    service: impl Into<PluginTarget<'a>>,
    tool_name: &str,
    arguments: Value,
    workspace_root: Option<&str>,
    cancel: Option<&AtomicBool>,
) -> Result<AiToolOutput, String> {
    let service = service.into();
    let catalog = service.catalog();
    let spec = ai_tools(&catalog)
        .into_iter()
        .find(|t| t.name == tool_name || t.id == tool_name)
        .ok_or_else(|| format!("Unknown ai.tool '{tool_name}'"))?;
    if !spec.executable {
        return Err(format!("ai.tool '{}' is not executable", spec.id));
    }
    let input = AiToolInput {
        tool_name: spec.name.clone(),
        arguments,
        workspace_root: workspace_root.map(str::to_owned),
    };
    let data = serde_json::to_value(&input).map_err(|err| err.to_string())?;
    let req = Request {
        generation: catalog.generation,
        kind: "extension".into(),
        command: spec.id,
        data,
        ..Request::default()
    };
    let raw = invoke_target_request(
        &service,
        req,
        Duration::from_millis(spec.timeout_ms),
        cancel,
        &format!("ai.tool ({tool_name})"),
        false,
    )?;
    serde_json::from_value(raw).map_err(|err| err.to_string())
}

// ---------------------------------------------------------------------------
// 7. `ide` feature Model Integration Helpers (RunConfiguration, Inspector, Profiler, Preview)
// ---------------------------------------------------------------------------

#[cfg(feature = "ide")]
impl From<&PluginBeforeLaunchSpec> for crate::BeforeLaunchStep {
    fn from(spec: &PluginBeforeLaunchSpec) -> Self {
        match spec {
            PluginBeforeLaunchSpec::SyncProject => Self::SyncProject,
            PluginBeforeLaunchSpec::Build => Self::Build,
            PluginBeforeLaunchSpec::CleanBuild => Self::CleanBuild,
            PluginBeforeLaunchSpec::HvigorTask { name, module } => Self::HvigorTask {
                name: name.clone(),
                module: module.clone(),
            },
            PluginBeforeLaunchSpec::ExternalTool { command } => Self::ExternalTool {
                command: command.clone(),
            },
        }
    }
}

/// Construct a new `RunConfiguration` seeded from a plugin `run.configurationType` schema.
#[cfg(feature = "ide")]
pub fn build_plugin_run_configuration(
    spec: &PluginRunConfigurationType,
    name: String,
    module_name: String,
    product_name: String,
) -> crate::RunConfiguration {
    let mut fields = BTreeMap::new();
    for field in &spec.fields {
        fields.insert(field.key.clone(), field.default_value.clone());
    }
    crate::RunConfiguration {
        kind: crate::RunConfigurationKind::Plugin,
        name,
        module_name,
        product_name,
        plugin_type: spec.id.clone(),
        plugin_fields: fields,
        before_launch: spec.default_before_launch.iter().map(Into::into).collect(),
        extra_args: spec.default_args.clone(),
        ..Default::default()
    }
}

/// Match an editor runnable (`tasks.scm` / `runnables.scm`) against registered
/// `run.configurationType` definitions without touching `plugin-tools.toml`.
#[cfg(feature = "ide")]
pub fn match_runnable_configuration(
    catalog: &Catalog,
    runnable_kind: &str,
    runnable_name: &str,
    file_path: Option<&std::path::Path>,
    module_name: &str,
    product_name: &str,
) -> Option<crate::RunConfiguration> {
    let spec = run_configuration_types(catalog)
        .into_iter()
        .find(|spec| spec.matches_runnable(runnable_kind))?;
    let name = if runnable_name.trim().is_empty() {
        spec.title.clone()
    } else {
        runnable_name.trim().to_owned()
    };
    let mut cfg = build_plugin_run_configuration(
        &spec,
        name,
        module_name.to_owned(),
        product_name.to_owned(),
    );
    cfg.plugin_fields
        .insert("_runnable_kind".into(), runnable_kind.trim().to_owned());
    if !runnable_name.trim().is_empty() {
        cfg.plugin_fields
            .insert("_runnable_name".into(), runnable_name.trim().to_owned());
    }
    if let Some(path) = file_path {
        cfg.plugin_fields
            .insert("_file".into(), path.to_string_lossy().into_owned());
    }
    Some(cfg)
}

/// Validate a plugin `RunConfiguration` locally against field schema and (when executable)
/// via its Wasm extension handler.
#[cfg(feature = "ide")]
pub fn validate_plugin_run_configuration<'a>(
    service: impl Into<PluginTarget<'a>>,
    cfg: &crate::RunConfiguration,
    workspace_root: &std::path::Path,
) -> Result<PluginRunConfigOutput, String> {
    let service = service.into();
    let catalog = service.catalog();
    let spec = find_run_configuration_type(&catalog, &cfg.plugin_type).ok_or_else(|| {
        format!(
            "Run configuration type '{}' is not registered or authorized",
            cfg.plugin_type
        )
    })?;
    let local_errors = spec.validate_fields(&cfg.plugin_fields);
    if !local_errors.is_empty() {
        return Ok(PluginRunConfigOutput {
            valid: false,
            errors: local_errors,
            logs: Vec::new(),
            summary: format!("{} validation failed", spec.title),
            exit_code: 1,
        });
    }
    if !spec.executable {
        return Ok(PluginRunConfigOutput {
            valid: true,
            errors: Vec::new(),
            logs: Vec::new(),
            summary: spec.rendered_command(&cfg.plugin_fields),
            exit_code: 0,
        });
    }
    let input = PluginRunConfigInput {
        action: PluginRunConfigAction::Validate,
        type_id: spec.type_id.clone(),
        config_name: cfg.name.clone(),
        workspace_root: workspace_root.to_string_lossy().into_owned(),
        module_name: cfg.module_name.clone(),
        product_name: cfg.product_name.clone(),
        target_name: cfg.target_name.clone(),
        build_mode: cfg.build_mode.as_str().to_owned(),
        debug: false,
        fields: cfg.plugin_fields.clone(),
        runnable_kind: cfg.plugin_fields.get("_runnable_kind").cloned(),
        runnable_name: cfg.plugin_fields.get("_runnable_name").cloned(),
        file_path: cfg.plugin_fields.get("_file").cloned(),
    };
    let data = serde_json::to_value(&input).map_err(|err| err.to_string())?;
    let req = Request {
        generation: catalog.generation,
        kind: "extension".into(),
        command: spec.id,
        data,
        ..Request::default()
    };
    let raw = invoke_target_request(
        &service,
        req,
        Duration::from_millis(spec.timeout_ms),
        None,
        &format!("Validate configuration '{}'", cfg.name),
        false,
    )?;
    serde_json::from_value(raw).map_err(|e| e.to_string())
}

/// Execute a `RunConfigurationKind::Plugin` configuration via declarative preview or Wasm handler.
#[cfg(feature = "ide")]
pub fn execute_plugin_run_configuration<'a>(
    service: impl Into<PluginTarget<'a>>,
    cfg: &crate::RunConfiguration,
    workspace_root: &std::path::Path,
    debug: bool,
    cancel: Option<&AtomicBool>,
) -> Result<PluginRunConfigOutput, String> {
    let service = service.into();
    let catalog = service.catalog();
    let spec = find_run_configuration_type(&catalog, &cfg.plugin_type).ok_or_else(|| {
        format!(
            "Run configuration type '{}' is not registered or authorized",
            cfg.plugin_type
        )
    })?;
    if debug && !spec.supports_debug {
        return Err(format!("'{}' does not support Debug mode", spec.title));
    }
    let local_errors = spec.validate_fields(&cfg.plugin_fields);
    if !local_errors.is_empty() {
        return Err(local_errors.join("; "));
    }
    if !spec.executable {
        let cmd = spec.rendered_command(&cfg.plugin_fields);
        if cmd.trim().is_empty() {
            return Err(format!(
                "Declarative configuration '{}' has neither a Wasm handler nor a command template",
                spec.title
            ));
        }
        return Ok(PluginRunConfigOutput {
            valid: true,
            errors: Vec::new(),
            logs: vec![format!("[plugin:{}] {cmd}", spec.id)],
            summary: cmd,
            exit_code: 0,
        });
    }
    let input = PluginRunConfigInput {
        action: PluginRunConfigAction::Run,
        type_id: spec.type_id.clone(),
        config_name: cfg.name.clone(),
        workspace_root: workspace_root.to_string_lossy().into_owned(),
        module_name: cfg.module_name.clone(),
        product_name: cfg.product_name.clone(),
        target_name: cfg.target_name.clone(),
        build_mode: cfg.build_mode.as_str().to_owned(),
        debug,
        fields: cfg.plugin_fields.clone(),
        runnable_kind: cfg.plugin_fields.get("_runnable_kind").cloned(),
        runnable_name: cfg.plugin_fields.get("_runnable_name").cloned(),
        file_path: cfg.plugin_fields.get("_file").cloned(),
    };
    let data = serde_json::to_value(&input).map_err(|err| err.to_string())?;
    let req = Request {
        generation: catalog.generation,
        kind: "extension".into(),
        command: spec.id,
        data,
        ..Request::default()
    };
    let raw = invoke_target_request(
        &service,
        req,
        Duration::from_millis(spec.timeout_ms),
        cancel,
        &format!("Run configuration '{}'", cfg.name),
        true,
    )?;
    let out: PluginRunConfigOutput = serde_json::from_value(raw).map_err(|e| e.to_string())?;
    if !out.valid && !out.errors.is_empty() {
        return Err(out.errors.join("; "));
    }
    if out.exit_code != 0 {
        return Err(if !out.errors.is_empty() {
            out.errors.join("; ")
        } else if !out.summary.is_empty() {
            out.summary
        } else {
            format!(
                "Configuration '{}' exited with code {}",
                cfg.name, out.exit_code
            )
        });
    }
    Ok(out)
}

/// Convert a `UiInspectorNode` and run an authorized `device.inspectorAction`.
#[cfg(feature = "ide")]
pub fn run_device_inspector_action<'a>(
    service: impl Into<PluginTarget<'a>>,
    action_id: &str,
    device_id: &str,
    snapshot: &crate::UiInspectorSnapshot,
    selected_node: Option<&crate::UiInspectorNode>,
) -> Result<PluginDeviceDecoration, String> {
    let service = service.into();
    let catalog = service.catalog();
    let spec = device_inspector_actions(&catalog)
        .into_iter()
        .find(|a| a.id == action_id)
        .ok_or_else(|| format!("Unknown or unauthorized device.inspectorAction '{action_id}'"))?;
    if spec.requires_selected_node && selected_node.is_none() {
        return Err(format!(
            "Action '{}' requires a selected ArkUI node",
            spec.title
        ));
    }
    if let Some(node) = selected_node
        && !spec.matches_widget(&node.widget_type)
    {
        return Err(format!(
            "Action '{}' does not apply to widget '{}'",
            spec.title, node.widget_type
        ));
    }
    let input = DeviceInspectorActionInput {
        action_id: spec.id.clone(),
        device_id: device_id.to_owned(),
        window_id: snapshot.window_id,
        screen_width: snapshot.screen_width,
        screen_height: snapshot.screen_height,
        node_count: snapshot.nodes.len(),
        selected_node: selected_node.map(|n| DeviceInspectorNodePayload {
            id: n.id.clone(),
            widget_type: n.widget_type.clone(),
            text: n.text.clone(),
            bounds: n.bounds.clone(),
            visible: n.visible,
            clickable: n.clickable,
            depth: n.depth,
            attributes: n.attributes.clone(),
        }),
    };
    let output = if !spec.executable {
        DeviceInspectorActionOutput {
            summary: spec.description.clone(),
            status_badge: (!spec.status_badge.is_empty()).then(|| spec.status_badge.clone()),
            ..Default::default()
        }
    } else {
        let data = serde_json::to_value(&input).map_err(|e| e.to_string())?;
        let req = Request {
            generation: catalog.generation,
            kind: "extension".into(),
            command: spec.id.clone(),
            data,
            ..Request::default()
        };
        let raw = invoke_target_request(
            &service,
            req,
            Duration::from_millis(spec.timeout_ms),
            None,
            &format!("device.inspectorAction ({})", spec.id),
            false,
        )?;
        serde_json::from_value(raw).map_err(|e| e.to_string())?
    };
    Ok(PluginDeviceDecoration {
        action_id: spec.id,
        plugin_id: spec.plugin_id,
        title: spec.title,
        status_badge: output
            .status_badge
            .or_else(|| (!spec.status_badge.is_empty()).then_some(spec.status_badge)),
        summary: output.summary,
        highlights: output.highlights,
        attributes: output.attributes,
        warnings: output.warnings,
    })
}

/// Run all authorized `profiler.analyzer` plugins matching `report`.
#[cfg(feature = "ide")]
pub fn run_profiler_analyzers<'a>(
    service: impl Into<PluginTarget<'a>>,
    report: &crate::ProfileReport,
) -> Vec<PluginProfilerAnalysis> {
    let service = service.into();
    let catalog = service.catalog();
    let specs = profiler_analyzers(&catalog);
    if specs.is_empty() {
        return Vec::new();
    }
    let kind_name = report
        .kind
        .map(|k| format!("{k:?}"))
        .unwrap_or_else(|| "Unknown".into());
    let input = ProfilerAnalyzerInput {
        device_id: report.device_id.clone(),
        sample_kind: kind_name.clone(),
        duration_ms: report.duration_ms,
        memory_mb: report.memory_mb,
        hotspots: report
            .hotspots
            .iter()
            .take(64)
            .map(|h| ProfilerHotspotPayload {
                symbol: h.symbol.clone(),
                module_name: h.module_name.clone(),
                self_ms: h.self_ms,
                total_ms: h.total_ms,
                percent: h.percent,
            })
            .collect(),
        span_count: report.spans.len(),
        frame_count: report.frames.len(),
        summary: report.summary.clone(),
    };
    let Ok(data) = serde_json::to_value(&input) else {
        return Vec::new();
    };
    let mut results = Vec::new();
    for spec in specs {
        if !spec.sample_kinds.is_empty()
            && !spec
                .sample_kinds
                .iter()
                .any(|k| k.eq_ignore_ascii_case(&kind_name) || k == "*")
        {
            continue;
        }
        let Ok(output) = (if spec.executable {
            let req = Request {
                generation: catalog.generation,
                kind: "extension".into(),
                command: spec.id.clone(),
                data: data.clone(),
                ..Request::default()
            };
            invoke_target_request(
                &service,
                req,
                Duration::from_millis(spec.timeout_ms),
                None,
                &format!("profiler.analyzer ({})", spec.id),
                false,
            )
            .and_then(|raw| serde_json::from_value(raw).map_err(|e| e.to_string()))
        } else {
            Ok(ProfilerAnalyzerOutput {
                summary: spec.description.clone(),
                lane_name: Some(spec.lane_title.clone()),
                ..Default::default()
            })
        }) else {
            continue;
        };
        let lane_name = output
            .lane_name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| spec.lane_title.clone());
        results.push(PluginProfilerAnalysis {
            analyzer_id: spec.id,
            plugin_id: spec.plugin_id,
            title: spec.title,
            lane_name,
            summary: output.summary,
            points: output.points,
            findings: output.findings,
        });
    }
    results
}

/// Run all authorized `preview.inspectorExtension` plugins for a parsed ArkUI `PreviewSnapshot`.
#[cfg(feature = "ide")]
pub fn run_preview_inspector_extensions<'a>(
    service: impl Into<PluginTarget<'a>>,
    snapshot: &crate::PreviewSnapshot,
    selected: Option<&crate::PreviewNode>,
) -> Vec<PluginPreviewInspection> {
    let service = service.into();
    let catalog = service.catalog();
    let specs = preview_inspector_extensions(&catalog);
    if specs.is_empty() {
        return Vec::new();
    }
    let to_summary = |n: &crate::PreviewNode| PreviewInspectorNodeSummary {
        kind: n.kind.clone(),
        label: n.label.clone(),
        depth: n.depth,
        props: n.props.clone(),
    };
    let input = PreviewInspectorInput {
        entry_file: snapshot.entry_file.to_string_lossy().into_owned(),
        component_name: snapshot.component_name.clone(),
        state_vars: snapshot.state_vars.clone(),
        nodes: snapshot.nodes.iter().take(256).map(to_summary).collect(),
        selected_node: selected.map(to_summary),
    };
    let Ok(data) = serde_json::to_value(&input) else {
        return Vec::new();
    };
    let mut results = Vec::new();
    for spec in specs {
        if let Some(sel) = selected
            && !spec.component_kinds.is_empty()
            && !spec
                .component_kinds
                .iter()
                .any(|k| k.eq_ignore_ascii_case(&sel.kind) || k == "*")
        {
            continue;
        }
        let Ok(output) = (if spec.executable {
            let req = Request {
                generation: catalog.generation,
                kind: "extension".into(),
                command: spec.id.clone(),
                data: data.clone(),
                ..Request::default()
            };
            invoke_target_request(
                &service,
                req,
                Duration::from_millis(spec.timeout_ms),
                None,
                &format!("preview.inspectorExtension ({})", spec.id),
                false,
            )
            .and_then(|raw| serde_json::from_value(raw).map_err(|e| e.to_string()))
        } else {
            Ok(PreviewInspectorOutput {
                summary: spec.description.clone(),
                ..Default::default()
            })
        }) else {
            continue;
        };
        results.push(PluginPreviewInspection {
            extension_id: spec.id,
            plugin_id: spec.plugin_id,
            title: spec.title,
            summary: output.summary,
            properties: output.properties,
            diagnostics: output.diagnostics,
        });
    }
    results
}

#[cfg(all(test, feature = "ide"))]
mod tests {
    use super::*;
    use crate::plugin::{Catalog, PluginInfo, Response};
    use std::sync::Mutex;

    type RequestHandler = Box<dyn Fn(&Request) -> Result<Response, String> + Send + Sync>;

    struct MockPluginService {
        catalog: Catalog,
        handler: RequestHandler,
        calls: Mutex<Vec<String>>,
    }

    impl PluginService for MockPluginService {
        fn catalog(&self) -> std::sync::Arc<Catalog> {
            std::sync::Arc::new(self.catalog.clone())
        }

        fn invoke(&self, request: Request) -> Result<Response, String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("{}:{}", request.kind, request.command));
            (self.handler)(&request)
        }
    }

    fn enabled_plugin(id: &str, perms: &[&str]) -> PluginInfo {
        PluginInfo {
            id: id.into(),
            enabled: true,
            permissions: perms.iter().map(|p| (*p).to_owned()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn run_configuration_type_parses_matches_runnable_and_executes() {
        let catalog = Catalog {
            generation: 1,
            plugins: vec![enabled_plugin("demo", &["extension.run.configurationType"])],
            extensions: vec![Extension {
                id: "demo.customRun".into(),
                plugin_id: "demo".into(),
                point: POINT_RUN_CONFIGURATION_TYPE.into(),
                version: 1,
                executable: true,
                config: serde_json::json!({
                    "type_id": "demo-script",
                    "title": "Demo Script",
                    "runnable_kinds": ["demo.script"],
                    "supports_debug": true,
                    "fields": [
                        { "key": "entry", "label": "Entry File", "kind": "path", "required": true, "default": "index.ets" },
                        { "key": "target", "label": "Target", "kind": "choice", "options": ["phone", "tablet"], "default": "phone" }
                    ],
                    "default_before_launch": [{ "kind": "sync_project" }]
                }),
            }],
            ..Default::default()
        };
        let cfg = match_runnable_configuration(
            &catalog,
            "demo.script",
            "Run Index",
            Some(std::path::Path::new("entry/src/main/ets/Index.ets")),
            "entry",
            "default",
        )
        .expect("runnable should map to plugin RunConfiguration");
        assert_eq!(cfg.kind, crate::RunConfigurationKind::Plugin);
        assert_eq!(cfg.plugin_type, "demo.customRun");
        assert_eq!(cfg.name, "Run Index");
        assert_eq!(
            cfg.before_launch,
            vec![crate::BeforeLaunchStep::SyncProject]
        );

        let svc = MockPluginService {
            catalog,
            handler: Box::new(|req| {
                let input: PluginRunConfigInput =
                    serde_json::from_value(req.data.clone()).map_err(|e| e.to_string())?;
                Ok(Response {
                    data: serde_json::json!({
                        "valid": true,
                        "errors": [],
                        "logs": [format!("executed {}", input.config_name)],
                        "summary": "ok",
                        "exit_code": 0
                    }),
                    ..Default::default()
                })
            }),
            calls: Mutex::new(Vec::new()),
        };
        let out = execute_plugin_run_configuration(
            &svc,
            &cfg,
            std::path::Path::new("/tmp/proj"),
            true,
            None,
        )
        .expect("plugin run config should succeed");
        assert_eq!(out.logs, vec!["executed Run Index"]);
        assert_eq!(out.exit_code, 0);
    }

    #[test]
    fn will_save_enforces_edit_permission_transforms_text_and_times_out_safely() {
        let catalog = Catalog {
            generation: 2,
            plugins: vec![enabled_plugin(
                "fmt",
                &[
                    "extension.ide.events",
                    "editor.read-document",
                    "editor.edit-document",
                ],
            )],
            extensions: vec![Extension {
                id: "fmt.willSave".into(),
                plugin_id: "fmt".into(),
                point: POINT_IDE_EVENTS.into(),
                version: 1,
                executable: true,
                config: serde_json::json!({
                    "events": ["document.willSave"],
                    "timeout_ms": 500
                }),
            }],
            ..Default::default()
        };

        let svc = MockPluginService {
            catalog: catalog.clone(),
            handler: Box::new(|req| {
                assert_eq!(req.data["event"], "document.willSave");
                Ok(Response {
                    data: serde_json::json!({
                        "allow": true,
                        "warnings": ["normalized newline"],
                        "edits": [{
                            "start_line": 0,
                            "start_col": 0,
                            "end_line": 0,
                            "end_col": 5,
                            "new_text": "hello"
                        }]
                    }),
                    ..Default::default()
                })
            }),
            calls: Mutex::new(Vec::new()),
        };

        let outcome = invoke_document_will_save(
            &svc,
            WillSaveInput {
                path: "entry/Index.ets".into(),
                language: "arkts".into(),
                text: "HELLO world".into(),
                reason: "manual".into(),
            },
            None,
        );
        assert!(outcome.allowed);
        assert!(outcome.modified);
        assert_eq!(outcome.text, "hello world");
        assert_eq!(outcome.warnings, vec!["normalized newline"]);

        // Hang simulation: verify detached bounded 500ms timeout returns promptly without deadlock.
        let slow_svc: std::sync::Arc<dyn PluginService> = std::sync::Arc::new(MockPluginService {
            catalog,
            handler: Box::new(|_| {
                std::thread::sleep(Duration::from_millis(1200));
                Ok(Response::default())
            }),
            calls: Mutex::new(Vec::new()),
        });
        let started = Instant::now();
        let timed = invoke_document_will_save(
            &slow_svc,
            WillSaveInput {
                path: "entry/Index.ets".into(),
                language: "arkts".into(),
                text: "HELLO".into(),
                reason: "manual".into(),
            },
            None,
        );
        assert!(!timed.allowed);
        assert_eq!(timed.timed_out, vec!["fmt.willSave"]);
        assert!(started.elapsed() < Duration::from_millis(1000));
    }

    #[test]
    fn vcs_pre_commit_and_build_before_veto_with_reason_and_filter_invalid_paths() {
        let catalog = Catalog {
            generation: 3,
            plugins: vec![enabled_plugin("policy", &["extension.ide.events"])],
            extensions: vec![Extension {
                id: "policy.hooks".into(),
                plugin_id: "policy".into(),
                point: POINT_IDE_EVENTS.into(),
                version: 1,
                executable: true,
                config: serde_json::json!({
                    "events": ["build.before", "vcs.preCommit"],
                    "timeout_ms": 600
                }),
            }],
            ..Default::default()
        };
        let svc = MockPluginService {
            catalog,
            handler: Box::new(|req| {
                let event = req.data["event"].as_str().unwrap_or_default();
                if event == "vcs.preCommit" {
                    let files = req.data["files"].as_array().cloned().unwrap_or_default();
                    assert_eq!(files, vec![serde_json::json!("src/Main.ets")]);
                    return Ok(Response {
                        data: serde_json::json!({
                            "allow": false,
                            "reason": "Missing copyright header in src/Main.ets"
                        }),
                        ..Default::default()
                    });
                }
                Ok(Response {
                    data: serde_json::json!({
                        "allow": false,
                        "reason": "Unsigned release build forbidden"
                    }),
                    ..Default::default()
                })
            }),
            calls: Mutex::new(Vec::new()),
        };

        let commit = invoke_vcs_pre_commit(
            &svc,
            &VcsPreCommitInput {
                workspace_root: "/tmp/repo".into(),
                message: "feat: bad".into(),
                files: vec!["src/Main.ets".into(), "../escape.ets".into()],
                amend: false,
            },
            None,
        );
        assert!(!commit.allowed);
        assert_eq!(
            commit.reason.as_deref(),
            Some("Missing copyright header in src/Main.ets")
        );

        let build = invoke_build_before(
            &svc,
            &BuildBeforeInput {
                operation: "build".into(),
                module_name: "entry".into(),
                ..Default::default()
            },
            None,
        );
        assert!(!build.allowed);
        assert_eq!(
            build.reason.as_deref(),
            Some("Unsigned release build forbidden")
        );
    }

    #[test]
    fn harmonyos_domain_extension_points_round_trip_with_permissions() {
        let catalog = Catalog {
            generation: 4,
            plugins: vec![enabled_plugin(
                "harmony-ext",
                &[
                    "extension.device.inspectorAction",
                    "extension.profiler.analyzer",
                    "extension.preview.inspectorExtension",
                    "extension.ai.inlineCompletion",
                    "extension.ai.contextProvider",
                    "extension.ai.tool",
                    "editor.read-document",
                ],
            )],
            extensions: vec![
                Extension {
                    id: "harmony-ext.checkOverdraw".into(),
                    plugin_id: "harmony-ext".into(),
                    point: POINT_DEVICE_INSPECTOR_ACTION.into(),
                    version: 1,
                    executable: true,
                    config: serde_json::json!({ "title": "Check PixelMap", "status_badge": "Audit" }),
                },
                Extension {
                    id: "harmony-ext.jank".into(),
                    plugin_id: "harmony-ext".into(),
                    point: POINT_PROFILER_ANALYZER.into(),
                    version: 1,
                    executable: true,
                    config: serde_json::json!({ "title": "Jank Analyzer", "lane_title": "Plugin Jank" }),
                },
                Extension {
                    id: "harmony-ext.a11y".into(),
                    plugin_id: "harmony-ext".into(),
                    point: POINT_PREVIEW_INSPECTOR_EXTENSION.into(),
                    version: 1,
                    executable: true,
                    config: serde_json::json!({ "title": "A11y Props" }),
                },
                Extension {
                    id: "harmony-ext.ghost".into(),
                    plugin_id: "harmony-ext".into(),
                    point: POINT_AI_INLINE_COMPLETION.into(),
                    version: 1,
                    executable: true,
                    config: serde_json::json!({ "title": "ArkTS Ghost", "languages": ["arkts"], "priority": 10 }),
                },
                Extension {
                    id: "harmony-ext.docs".into(),
                    plugin_id: "harmony-ext".into(),
                    point: POINT_AI_CONTEXT_PROVIDER.into(),
                    version: 1,
                    executable: true,
                    config: serde_json::json!({ "title": "Kit Docs" }),
                },
                Extension {
                    id: "harmony-ext.hilogs".into(),
                    plugin_id: "harmony-ext".into(),
                    point: POINT_AI_TOOL.into(),
                    version: 1,
                    executable: true,
                    config: serde_json::json!({ "name": "scan_kit", "description": "Inspect HarmonyOS kit usage" }),
                },
            ],
            ..Default::default()
        };

        let svc = MockPluginService {
            catalog,
            handler: Box::new(|req| {
                let data = match req.command.as_str() {
                    "harmony-ext.checkOverdraw" => serde_json::json!({
                        "summary": "Node uses 4096B pixelMap",
                        "highlights": ["img_1"],
                        "attributes": [["plugin.audit", "ok"]]
                    }),
                    "harmony-ext.jank" => serde_json::json!({
                        "summary": "1 dropped frame",
                        "points": [{"elapsed_ms": 16, "label": "frame", "value": 24.5}],
                        "findings": [{"severity": "warning", "title": "Long build()", "detail": "24.5ms > 16ms"}]
                    }),
                    "harmony-ext.a11y" => serde_json::json!({
                        "summary": "Missing accessibilityText",
                        "properties": [["a11y.role", "button"]],
                        "diagnostics": [{"component": "Index", "severity": "warning", "message": "Add accessibilityText"}]
                    }),
                    "harmony-ext.ghost" => serde_json::json!({
                        "completion": "Text('Hello HarmonyOS')"
                    }),
                    "harmony-ext.docs" => serde_json::json!({
                        "snippets": [{"title": "ArkUI Button", "content": "Button()...", "source": "kit", "relevance": 0.9}]
                    }),
                    "harmony-ext.hilogs" => serde_json::json!({
                        "content": "Found @ohos.arkui.UIContext",
                        "is_error": false
                    }),
                    _ => serde_json::json!({}),
                };
                Ok(Response {
                    data,
                    ..Default::default()
                })
            }),
            calls: Mutex::new(Vec::new()),
        };

        let snap = crate::UiInspectorSnapshot {
            nodes: vec![crate::UiInspectorNode {
                id: "img_1".into(),
                widget_type: "Image".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let dev_dec = run_device_inspector_action(
            &svc,
            "harmony-ext.checkOverdraw",
            "dev-1",
            &snap,
            snap.nodes.first(),
        )
        .unwrap();
        assert_eq!(dev_dec.highlights, vec!["img_1"]);

        let prof = run_profiler_analyzers(
            &svc,
            &crate::ProfileReport {
                kind: Some(crate::ProfileSampleKind::Frame),
                ..Default::default()
            },
        );
        assert_eq!(prof.len(), 1);
        assert_eq!(prof[0].lane_name, "Plugin Jank");
        assert_eq!(prof[0].findings.len(), 1);

        let prev = run_preview_inspector_extensions(
            &svc,
            &crate::PreviewSnapshot {
                component_name: "Index".into(),
                ..Default::default()
            },
            None,
        );
        assert_eq!(prev.len(), 1);
        assert_eq!(
            prev[0].properties,
            vec![("a11y.role".into(), "button".into())]
        );

        let ghost = invoke_ai_inline_completion(
            &svc,
            &AiInlineCompletionInput {
                file_path: "Index.ets".into(),
                language: "arkts".into(),
                prefix: "build() {\n  ".into(),
                suffix: String::new(),
                line: 1,
                column: 2,
            },
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(ghost.completion, "Text('Hello HarmonyOS')");

        let ctx = collect_ai_context(
            &svc,
            &AiContextProviderInput {
                prompt: "How to use Button?".into(),
                task: "Ask".into(),
                ..Default::default()
            },
            None,
        );
        assert_eq!(ctx.len(), 1);

        let tool_res = invoke_ai_tool(
            &svc,
            "scan_kit",
            serde_json::json!({}),
            Some("/tmp/proj"),
            None,
        )
        .unwrap();
        assert_eq!(tool_res.content, "Found @ohos.arkui.UIContext");
    }

    #[test]
    fn validate_plugin_run_configuration_enforces_bounded_timeout() {
        let catalog = Catalog {
            generation: 1,
            plugins: vec![enabled_plugin("slow", &["extension.run.configurationType"])],
            extensions: vec![Extension {
                id: "slow.runner".into(),
                plugin_id: "slow".into(),
                point: POINT_RUN_CONFIGURATION_TYPE.into(),
                version: 1,
                executable: true,
                config: serde_json::json!({
                    "type_id": "slow-type",
                    "title": "Slow Runner",
                    "timeout_ms": 500
                }),
            }],
            ..Default::default()
        };
        let slow_svc: std::sync::Arc<dyn PluginService> = std::sync::Arc::new(MockPluginService {
            catalog: catalog.clone(),
            handler: Box::new(|_| {
                std::thread::sleep(Duration::from_millis(1200));
                Ok(Response::default())
            }),
            calls: Mutex::new(Vec::new()),
        });
        let spec = &run_configuration_types(&catalog)[0];
        let cfg =
            build_plugin_run_configuration(spec, "Slow".into(), "entry".into(), "default".into());
        let started = Instant::now();
        let err = validate_plugin_run_configuration(&slow_svc, &cfg, std::path::Path::new("/tmp"))
            .unwrap_err();
        assert!(err.contains("timed out"), "unexpected error: {err}");
        assert!(started.elapsed() < Duration::from_millis(1000));
    }
}
