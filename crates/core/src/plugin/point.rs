//! Define a versioned extension point in any Rust host.
//!
//! The host chooses the request and response types, the plugin supplies a
//! contribution ID and configuration in `[[extensions]]`. Binding reads one
//! catalog snapshot and executes no plugin code. Run calls off the UI thread.
//!
//! ```
//! use open_deveco_core::plugin::{PluginService, point::{ExtensionPoint, PointError}};
//! use serde::Deserialize;
//!
//! #[derive(Deserialize)]
//! struct MetricsConfig { units: String }
//!
//! struct Metrics;
//! impl ExtensionPoint for Metrics {
//!     const ID: &'static str = "example.text-metrics";
//!     const VERSION: u32 = 1;
//!     type Config = MetricsConfig;
//!     type Input = str;
//!     type Output = u64;
//! }
//!
//! fn count(host: &dyn PluginService, text: &str) -> Result<u64, PointError> {
//!     let metrics = Metrics::bind(host);
//!     metrics.invoke("example.demo-tools.word-count", text)
//! }
//! ```
//!
//! A guest implementing `Extension::provider` receives the contribution ID
//! as `request.command` and only the supplied input as `request.data`. No
//! editor state or configuration is implicitly included in the payload.

use std::fmt;

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::plugin::{PluginService, Request};

/// The version matches the contribution schema, independently of the plugin
/// version or SDK ABI. Use `()` for an omitted configuration or empty input.
pub trait ExtensionPoint: Sized {
    const ID: &'static str;
    const VERSION: u32;
    /// Additional schema versions that have the same input and output contract.
    /// Config decoding may be customized with [`Self::parse_config`].
    const COMPATIBLE_VERSIONS: &'static [u32] = &[];
    /// Require the user to grant `extension.<ID>` before exposing a provider.
    /// Hosts must opt in for points that disclose sensitive inputs or provide
    /// privileged functionality. This never grants Wasm direct access to the OS.
    const REQUIRES_APPROVAL: bool = false;
    type Config: DeserializeOwned;
    type Input: Serialize + ?Sized;
    type Output: DeserializeOwned;

    /// Normalize older schemas into one host DTO. The default requires a common shape.
    fn parse_config(_version: u32, config: &serde_json::Value) -> Result<Self::Config, String> {
        Self::Config::deserialize(config).map_err(|e| e.to_string())
    }

    /// Bind enabled providers for the declared ID, compatible versions and grants.
    fn bind(service: &dyn PluginService) -> Binding<'_, Self> {
        let catalog = service.catalog();
        let grant = Self::REQUIRES_APPROVAL.then(|| format!("extension.{}", Self::ID));
        let providers = catalog
            .extensions
            .iter()
            .filter(|entry| {
                entry.point == Self::ID
                    && (entry.version == Self::VERSION
                        || Self::COMPATIBLE_VERSIONS.contains(&entry.version))
                    && grant
                        .as_ref()
                        .is_none_or(|name| catalog.has_permission(&entry.plugin_id, name))
            })
            .map(|declaration| Provider {
                id: declaration.id.clone(),
                plugin_id: declaration.plugin_id.clone(),
                executable: declaration.executable,
                version: declaration.version,
                config: Self::parse_config(declaration.version, &declaration.config)
                    .map_err(PointError::InvalidConfig),
            })
            .collect();
        Binding {
            service,
            generation: catalog.generation,
            providers,
        }
    }
}

/// A matching contribution. Keep malformed configurations visible to the
/// host so it can diagnose one provider without hiding the others.
#[derive(Debug)]
pub struct Provider<C> {
    pub id: String,
    pub plugin_id: String,
    pub executable: bool,
    pub version: u32,
    pub config: Result<C, PointError>,
}

/// Snapshot of one extension point. Bind again after a registry change.
pub struct Binding<'a, P: ExtensionPoint> {
    service: &'a dyn PluginService,
    generation: u64,
    providers: Vec<Provider<P::Config>>,
}

/// Contribution ID and its independent result, in catalog order.
pub type Outcome<'a, T> = (&'a str, Result<T, PointError>);

impl<P: ExtensionPoint> Binding<'_, P> {
    pub fn providers(&self) -> &[Provider<P::Config>] {
        &self.providers
    }

    /// Invoke an exact contribution ID. IDs belonging to other points or
    /// versions cannot be called via this binding.
    pub fn invoke(&self, id: &str, input: &P::Input) -> Result<P::Output, PointError> {
        self.invoke_with_text(id, String::new(), input)
    }

    /// Invoke an exact contribution ID while supplying host-owned `document_text`
    /// so authorized host `syntax_*` calls inspect it without leaking paths.
    pub fn invoke_with_text(
        &self,
        id: &str,
        document_text: String,
        input: &P::Input,
    ) -> Result<P::Output, PointError> {
        let provider = self
            .providers
            .iter()
            .find(|p| p.id == id)
            .ok_or(PointError::UnknownProvider)?;
        let payload =
            serde_json::to_value(input).map_err(|e| PointError::InvalidInput(e.to_string()))?;
        self.call(provider, document_text, payload)
    }

    /// Send the same explicit input to every matching provider, sequentially.
    /// Declarative contributions report `NotExecutable` without running code.
    pub fn broadcast(&self, input: &P::Input) -> Vec<Outcome<'_, P::Output>> {
        self.broadcast_with_text(String::new(), input)
    }

    /// Broadcast input along with host-owned `document_text` for syntax queries.
    pub fn broadcast_with_text(
        &self,
        document_text: String,
        input: &P::Input,
    ) -> Vec<Outcome<'_, P::Output>> {
        let payload =
            serde_json::to_value(input).map_err(|e| PointError::InvalidInput(e.to_string()));
        self.providers
            .iter()
            .map(|provider| {
                let result = payload
                    .clone()
                    .and_then(|data| self.call(provider, document_text.clone(), data));
                (provider.id.as_str(), result)
            })
            .collect()
    }

    fn call(
        &self,
        provider: &Provider<P::Config>,
        text: String,
        data: serde_json::Value,
    ) -> Result<P::Output, PointError> {
        provider.config.as_ref().map_err(Clone::clone)?;
        if !provider.executable {
            return Err(PointError::NotExecutable);
        }
        if self.service.catalog().generation != self.generation {
            return Err(PointError::StaleCatalog);
        }
        let reply = self.service.invoke(Request {
            generation: self.generation,
            kind: "extension".into(),
            command: provider.id.clone(),
            text,
            data,
            ..Request::default()
        });
        if self.service.catalog().generation != self.generation {
            return Err(PointError::StaleCatalog);
        }
        serde_json::from_value(reply.map_err(PointError::Invocation)?.data)
            .map_err(|e| PointError::InvalidOutput(e.to_string()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PointError {
    UnknownProvider,
    NotExecutable,
    StaleCatalog,
    InvalidConfig(String),
    InvalidInput(String),
    Invocation(String),
    InvalidOutput(String),
}

impl fmt::Display for PointError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownProvider => f.write_str("Unknown extension provider"),
            Self::NotExecutable => f.write_str("Declarative provider has no executable handler"),
            Self::StaleCatalog => f.write_str("Extension catalog changed, bind the point again"),
            Self::InvalidConfig(e) => write!(f, "Invalid provider configuration: {e}"),
            Self::InvalidInput(e) => write!(f, "Invalid provider input: {e}"),
            Self::Invocation(e) => write!(f, "Provider failed: {e}"),
            Self::InvalidOutput(e) => write!(f, "Invalid provider output: {e}"),
        }
    }
}

impl std::error::Error for PointError {}

/// Standardized extension points for deep CodeInsight, stub indexing,
/// batch code inspections, completion weighers, templates, and typing handlers.
pub mod code_insight {
    use super::ExtensionPoint;
    use serde::{Deserialize, Serialize};
    use serde_json::Value;
    use std::collections::BTreeMap;

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct TextSpan {
        pub start_line: u32,
        pub start_col: u32,
        pub end_line: u32,
        pub end_col: u32,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct RuleTextEdit {
        pub range: TextSpan,
        pub new_text: String,
    }

    // --- 1. SQLite-backed FileBasedIndex / Stub Index (`index.provider`) ---

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct IndexProviderConfig {
        pub languages: Vec<String>,
        pub extensions: Vec<String>,
        pub stub_version: u32,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct IndexFileInput {
        pub uri: String,
        pub language: String,
        pub text: String,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct IndexStubEntry {
        pub key: String,
        pub kind: String,
        pub name: String,
        #[serde(default)]
        pub container: Option<String>,
        pub start_line: u32,
        pub start_col: u32,
        pub end_line: u32,
        pub end_col: u32,
        #[serde(default)]
        pub payload: Value,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct IndexFileOutput {
        pub stubs: Vec<IndexStubEntry>,
    }

    pub struct IndexProvider;
    impl ExtensionPoint for IndexProvider {
        const ID: &'static str = "index.provider";
        const VERSION: u32 = 1;
        type Config = IndexProviderConfig;
        type Input = IndexFileInput;
        type Output = IndexFileOutput;
    }

    // --- 2. Batch Inspection Rules (`inspection.provider`) ---

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct InspectionRuleSpec {
        pub id: String,
        pub group: String,
        pub severity: String,
        pub title: String,
        pub description: String,
        pub enabled: bool,
        pub supports_fix: bool,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct InspectionProviderConfig {
        pub languages: Vec<String>,
        pub rules: Vec<InspectionRuleSpec>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct InspectionInput {
        pub uri: String,
        pub language: String,
        pub text: String,
        #[serde(default)]
        pub enabled_rules: BTreeMap<String, String>,
        #[serde(default)]
        pub selected_range: Option<TextSpan>,
        #[serde(default)]
        pub fix_codes: Vec<String>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct InspectionFinding {
        pub code: String,
        pub severity: String,
        pub message: String,
        pub range: TextSpan,
        pub fix_title: Option<String>,
        pub fix_edits: Vec<RuleTextEdit>,
    }

    impl Default for InspectionFinding {
        fn default() -> Self {
            Self {
                code: String::new(),
                severity: "warn".into(),
                message: String::new(),
                range: TextSpan::default(),
                fix_title: None,
                fix_edits: Vec::new(),
            }
        }
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct InspectionOutput {
        pub findings: Vec<InspectionFinding>,
    }

    pub struct InspectionProvider;
    impl ExtensionPoint for InspectionProvider {
        const ID: &'static str = "inspection.provider";
        const VERSION: u32 = 1;
        type Config = InspectionProviderConfig;
        type Input = InspectionInput;
        type Output = InspectionOutput;
    }

    // --- 3. Completion Weigher (`completion.weigher`) ---

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct CompletionWeigherConfig {
        pub languages: Vec<String>,
        pub priority: i32,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct CompletionWeighCandidate {
        pub index: usize,
        pub label: String,
        pub kind: String,
        #[serde(default)]
        pub detail: Option<String>,
        #[serde(default)]
        pub sort_text: Option<String>,
        #[serde(default)]
        pub filter_text: Option<String>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct CompletionWeighInput {
        pub uri: String,
        pub language: String,
        pub prefix: String,
        pub line: u32,
        pub character: u32,
        pub candidates: Vec<CompletionWeighCandidate>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct CompletionWeightAdjustment {
        pub index: usize,
        pub weight: i32,
        #[serde(default)]
        pub sort_text: Option<String>,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct CompletionWeighOutput {
        pub weights: Vec<CompletionWeightAdjustment>,
    }

    pub struct CompletionWeigher;
    impl ExtensionPoint for CompletionWeigher {
        const ID: &'static str = "completion.weigher";
        const VERSION: u32 = 1;
        type Config = CompletionWeigherConfig;
        type Input = CompletionWeighInput;
        type Output = CompletionWeighOutput;
    }

    // --- 4. Plugin Live Templates (`codeInsight.liveTemplate`) ---

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct LiveTemplateVarSpec {
        pub name: String,
        pub default_value: String,
        pub expression: String,
        pub always_stop_at: bool,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct PluginLiveTemplateSpec {
        pub abbreviation: String,
        pub description: String,
        pub body: String,
        pub scopes: Vec<String>,
        pub file_patterns: Vec<String>,
        pub psi_kinds: Vec<String>,
        pub variables: Vec<LiveTemplateVarSpec>,
        pub expand_variables: bool,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct LiveTemplateProviderConfig {
        pub templates: Vec<PluginLiveTemplateSpec>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct LiveTemplateEvalInput {
        pub abbreviation: String,
        pub language: String,
        pub path: String,
        pub text: String,
        pub line: u32,
        pub character: u32,
        pub scope: String,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct LiveTemplateVarValue {
        pub value: String,
        pub choices: Vec<String>,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct LiveTemplateEvalOutput {
        pub variables: BTreeMap<String, LiveTemplateVarValue>,
    }

    pub struct LiveTemplateProvider;
    impl ExtensionPoint for LiveTemplateProvider {
        const ID: &'static str = "codeInsight.liveTemplate";
        const VERSION: u32 = 1;
        type Config = LiveTemplateProviderConfig;
        type Input = LiveTemplateEvalInput;
        type Output = LiveTemplateEvalOutput;
    }

    // --- 5. Plugin Postfix Templates (`codeInsight.postfixTemplate`) ---

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct PluginPostfixTemplateSpec {
        pub key: String,
        pub description: String,
        pub example: String,
        pub languages: Vec<String>,
        pub scopes: Vec<String>,
        pub body: String,
        pub priority: i32,
        pub dynamic: bool,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct PostfixTemplateProviderConfig {
        pub templates: Vec<PluginPostfixTemplateSpec>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct PostfixEvalInput {
        pub key: String,
        pub language: String,
        pub path: String,
        pub text: String,
        pub receiver: String,
        pub receiver_start: usize,
        pub receiver_end: usize,
        pub line: u32,
        pub character: u32,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct PostfixEvalOutput {
        pub applicable: bool,
        pub replacement: Option<String>,
        pub cursor_offset: Option<usize>,
    }

    pub struct PostfixTemplateProvider;
    impl ExtensionPoint for PostfixTemplateProvider {
        const ID: &'static str = "codeInsight.postfixTemplate";
        const VERSION: u32 = 1;
        type Config = PostfixTemplateProviderConfig;
        type Input = PostfixEvalInput;
        type Output = PostfixEvalOutput;
    }

    // --- 6. TypedHandler & EnterHandler (`editor.typedHandler`, `editor.enterHandler`) ---

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct TypedHandlerConfig {
        pub languages: Vec<String>,
        pub trigger_chars: Vec<String>,
        pub priority: i32,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct TypedHandlerInput {
        pub language: String,
        pub path: String,
        pub ch: String,
        pub text: String,
        pub line: u32,
        pub character: u32,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct TypedHandlerAction {
        pub handled: bool,
        pub stop_propagation: bool,
        pub edits: Vec<RuleTextEdit>,
        pub cursor: Option<(u32, u32)>,
        pub trigger_completion: bool,
        pub trigger_parameter_info: bool,
    }

    pub struct TypedHandlerProvider;
    impl ExtensionPoint for TypedHandlerProvider {
        const ID: &'static str = "editor.typedHandler";
        const VERSION: u32 = 1;
        type Config = TypedHandlerConfig;
        type Input = TypedHandlerInput;
        type Output = TypedHandlerAction;
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct EnterHandlerConfig {
        pub languages: Vec<String>,
        pub priority: i32,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct EnterHandlerInput {
        pub language: String,
        pub path: String,
        pub text: String,
        pub line: u32,
        pub character: u32,
        pub indent_unit: String,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct EnterHandlerAction {
        pub handled: bool,
        pub stop_propagation: bool,
        pub edits: Vec<RuleTextEdit>,
        pub cursor: Option<(u32, u32)>,
    }

    pub struct EnterHandlerProvider;
    impl ExtensionPoint for EnterHandlerProvider {
        const ID: &'static str = "editor.enterHandler";
        const VERSION: u32 = 1;
        type Config = EnterHandlerConfig;
        type Input = EnterHandlerInput;
        type Output = EnterHandlerAction;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::{Catalog, Extension, Response};
    use serde_json::json;
    use std::sync::{Arc, RwLock};

    #[derive(Deserialize)]
    struct Config {
        units: String,
    }

    struct Metrics;
    impl ExtensionPoint for Metrics {
        const ID: &'static str = "example.metrics";
        const VERSION: u32 = 1;
        type Config = Config;
        type Input = str;
        type Output = u64;
    }

    struct Mock(RwLock<Arc<Catalog>>);

    impl Mock {
        fn new(ids: &[&str]) -> Self {
            let extensions = ids
                .iter()
                .map(|id| Extension {
                    id: format!("demo.{id}"),
                    plugin_id: "demo".into(),
                    point: if *id == "foreign" {
                        "other"
                    } else {
                        Metrics::ID
                    }
                    .into(),
                    version: if *id == "future" { 2 } else { Metrics::VERSION },
                    executable: *id != "static",
                    config: if *id == "malformed" {
                        json!(42)
                    } else {
                        json!({"units":"words"})
                    },
                })
                .collect();
            Self(RwLock::new(Arc::new(Catalog {
                generation: 5,
                extensions,
                ..Catalog::default()
            })))
        }
    }

    impl PluginService for Mock {
        fn catalog(&self) -> Arc<Catalog> {
            self.0.read().unwrap().clone()
        }

        fn invoke(&self, request: Request) -> Result<Response, String> {
            assert_eq!(request.kind, "extension");
            assert_eq!(request.generation, 5);
            assert_eq!(request.data, "two words");
            assert!(
                request.target.is_empty()
                    && request.text.is_empty()
                    && request.selection.is_empty()
            );
            let data = match request.command.as_str() {
                "demo.fail" => return Err("Denied".into()),
                "demo.invalid" => json!("unknown"),
                "demo.ok" => json!(2),
                "demo.reload" => {
                    *self.0.write().unwrap() = Arc::new(Catalog {
                        generation: 6,
                        ..Catalog::default()
                    });
                    json!(2)
                }
                _ => panic!("unexpected provider call"),
            };
            Ok(Response {
                data,
                ..Response::default()
            })
        }
    }

    #[test]
    fn scopes_by_point_and_version_and_checks_configuration() {
        let mock = Mock::new(&["future", "foreign", "ok"]);
        let metrics = Metrics::bind(&mock);
        let [provider] = metrics.providers() else {
            panic!("expected one matching provider")
        };
        assert_eq!(provider.config.as_ref().unwrap().units, "words");
        assert_eq!(provider.plugin_id, "demo");
        assert_eq!(metrics.invoke(&provider.id, "two words"), Ok(2));
        for id in ["demo.foreign", "demo.future"] {
            assert_eq!(
                metrics.invoke(id, "two words"),
                Err(PointError::UnknownProvider)
            );
        }
    }

    #[test]
    fn sensitive_point_requires_approval_and_can_migrate_explicit_versions() {
        struct Private;
        impl ExtensionPoint for Private {
            const ID: &'static str = Metrics::ID;
            const VERSION: u32 = 2;
            const COMPATIBLE_VERSIONS: &'static [u32] = &[1];
            const REQUIRES_APPROVAL: bool = true;
            type Config = String;
            type Input = str;
            type Output = u64;
            fn parse_config(version: u32, config: &serde_json::Value) -> Result<String, String> {
                Ok(format!(
                    "{version}:{}",
                    config["units"].as_str().ok_or("missing units")?
                ))
            }
        }
        let mock = Mock::new(&["ok", "future"]);
        assert!(Private::bind(&mock).providers().is_empty());
        let mut snapshot = (*mock.catalog()).clone();
        snapshot.plugins.push(crate::plugin::PluginInfo {
            id: "demo".into(),
            permissions: vec!["extension.example.metrics".into()],
            ..Default::default()
        });
        *mock.0.write().unwrap() = Arc::new(snapshot.clone());
        assert!(Private::bind(&mock).providers().is_empty());
        snapshot.plugins[0].enabled = true;
        *mock.0.write().unwrap() = Arc::new(snapshot);
        let bound = Private::bind(&mock);
        assert_eq!(bound.providers().len(), 2);
        assert_eq!(bound.providers()[0].config.as_deref(), Ok("1:words"));
        assert_eq!(bound.providers()[1].config.as_deref(), Ok("2:words"));
    }

    #[test]
    fn broadcast_preserves_order_and_isolates_failures() {
        let mock = Mock::new(&["malformed", "static", "fail", "invalid", "ok"]);
        let metrics = Metrics::bind(&mock);
        let results = metrics.broadcast("two words");
        assert!(matches!(
            results.as_slice(),
            [
                ("demo.malformed", Err(PointError::InvalidConfig(_))),
                ("demo.static", Err(PointError::NotExecutable)),
                ("demo.fail", Err(PointError::Invocation(_))),
                ("demo.invalid", Err(PointError::InvalidOutput(_))),
                ("demo.ok", Ok(2))
            ]
        ));
    }

    #[test]
    fn old_binding_cannot_dispatch_or_publish_results_after_reload() {
        let mock = Mock::new(&["reload", "ok"]);
        let metrics = Metrics::bind(&mock);
        assert_eq!(
            metrics.invoke("demo.reload", "two words"),
            Err(PointError::StaleCatalog)
        );
        assert_eq!(
            metrics.invoke("demo.ok", "two words"),
            Err(PointError::StaleCatalog)
        );
        assert!(Metrics::bind(&mock).providers().is_empty());
    }
}
