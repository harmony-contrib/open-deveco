use super::Condition;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// ABI major and host protocol version negotiated with the manifest.
pub const API_VERSION: &str = "1";
pub const HOST_API_VERSION: &str = "1.6.0";
pub const SCHEMA_VERSION: u32 = 1;

/// UTF-16 LSP coordinates. The host redacts fields the user did not grant.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Request {
    pub generation: u64,
    pub kind: String,
    pub command: String,
    pub language: String,
    /// Display name only. Never a filesystem capability.
    pub target: String,
    pub text: String,
    pub selection: String,
    pub line: u32,
    pub column: u32,
    /// Validated preferences of the receiving plugin, including defaults.
    /// Host dispatch always replaces caller-supplied preferences.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, Value>,
    /// Protocol payload, e.g. LSP params or an extension-specific DTO.
    pub data: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Response {
    pub message: Option<String>,
    pub replace_selection: Option<String>,
    pub data: Value,
}

/// Declarative editor overlay. Coordinates are zero-based UTF-16.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Annotation {
    pub kind: String,
    pub line: u32,
    pub column: u32,
    pub end_line: Option<u32>,
    pub end_column: Option<u32>,
    pub title: String,
    pub color: String,
    pub command: String,
}

/// A dependency's declared version is a SemVer requirement. Only the host
/// supplies the installed version and state for the active workspace.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Dependency {
    pub id: String,
    pub version: String,
    #[serde(default)]
    pub optional: bool,
    #[serde(skip)]
    pub installed_version: Option<String>,
    #[serde(skip)]
    pub state: DependencyState,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DependencyState {
    Active,
    #[default]
    Missing,
    Disabled,
    Incompatible,
    Blocked,
    Cycle,
}

#[derive(Debug, Clone, Default)]
pub struct PluginInfo {
    pub id: String,
    pub names: BTreeMap<String, String>,
    pub descriptions: BTreeMap<String, String>,
    pub name: String,
    pub version: String,
    pub description: String,
    /// Approved for this workspace or globally, even while waiting for a dependency.
    pub authorized: bool,
    pub dependencies: Vec<Dependency>,
    /// Authorized and all required dependencies are active.
    pub enabled: bool,
    /// Installed from a verified source, pinned to its signing key.
    pub signed: bool,
    /// Embedded by the host. Can be disabled but not overwritten.
    pub builtin: bool,
    pub host: super::host::HostOptions,
    pub workspace_only: bool,
    pub permissions: Vec<String>,
    pub error: Option<String>,
    pub settings: Vec<Setting>,
    pub values: BTreeMap<String, Value>,
}

impl PluginInfo {
    pub fn localized_name(&self, locale: &str) -> &str {
        self.names.get(locale).unwrap_or(&self.name)
    }
    pub fn localized_description(&self, locale: &str) -> &str {
        self.descriptions.get(locale).unwrap_or(&self.description)
    }
}

/// A verified candidate. Pass it back unchanged for installation. The host
/// validates the source and the entire candidate again before publishing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Release {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub permissions: Vec<String>,
    pub digest: String,
    pub installed_version: Option<String>,
}

/// One manifest preference. The default is the type discriminator.
/// Supported types are bool, signed integer and UTF-8 string (optionally an enum).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub key: String,
    pub title: String,
    #[serde(default)]
    pub titles: BTreeMap<String, String>,
    #[serde(default)]
    pub description: String,
    pub default: Value,
    #[serde(default)]
    pub choices: Vec<String>,
    pub min: Option<i64>,
    pub max: Option<i64>,
}

impl Setting {
    pub fn localized_title(&self, locale: &str) -> &str {
        self.titles
            .get(locale)
            .map(String::as_str)
            .unwrap_or(&self.title)
    }

    pub fn validate(&self, value: &Value) -> Result<(), String> {
        let problem = if self.default.is_boolean() {
            (!value.is_boolean()).then_some("expected a boolean")
        } else if self.default.is_i64() {
            match value.as_i64() {
                None => Some("expected a signed integer"),
                Some(n)
                    if self.min.is_some_and(|lo| n < lo) || self.max.is_some_and(|hi| n > hi) =>
                {
                    Some("integer outside the declared range")
                }
                _ => None,
            }
        } else if self.default.is_string() {
            match value.as_str() {
                None => Some("expected a string"),
                Some(s) if s.len() > 4096 => Some("string exceeds 4096 bytes"),
                Some(s) if !self.choices.is_empty() && !self.choices.iter().any(|v| v == s) => {
                    Some("value is not one of the declared choices")
                }
                _ => None,
            }
        } else {
            Some("unsupported default type")
        };
        match problem {
            None => Ok(()),
            Some(message) => Err(format!("Setting {}: {message}", self.key)),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    #[serde(skip)]
    pub plugin_id: String,
    pub id: String,
    pub name: String,
    pub colors: BTreeMap<String, String>,
    pub syntax: BTreeMap<String, String>,
}

/// Manifest paths and resolved Tree-sitter query programs are kept separate.
/// Only the package loader can populate the programs consumed by the LSP.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GrammarQueries {
    pub highlights: String,
    pub folds: String,
    pub outline: String,
    pub injections: String,
    pub brackets: String,
    pub indents: String,
    pub textobjects: String,
    pub runnables: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Language {
    #[serde(skip)]
    pub plugin_id: String,
    pub id: String,
    pub name: String,
    pub extensions: Vec<String>,
    pub filenames: Vec<String>,
    pub line_comment: String,
    pub keywords: Vec<String>,
    pub patterns: BTreeMap<String, String>,
    pub snippets: BTreeMap<String, String>,
    pub snippet_file: String,
    #[serde(skip)]
    pub snippet_source: String,
    pub grammar_file: String,
    #[serde(skip)]
    pub grammar_source: String,
    pub providers: Vec<String>,
    /// Auxiliary providers augment existing language IDs without claiming files.
    pub targets: Vec<String>,
    pub priority: i32,
    pub exclusive: bool,
    /// Native adapters can only be selected by an embedded host manifest.
    pub adapter: String,
    pub methods: Vec<String>,
    pub grammar: String,
    pub grammar_wasm: String,
    #[serde(rename = "queries")]
    pub query_files: GrammarQueries,
    #[serde(skip)]
    pub queries: GrammarQueries,
    pub tab_size: u32,
    pub server: bool,
    pub workspace: bool,
    pub index_workspace: bool,
}

impl Language {
    /// Whether the syntax service can produce document scopes for this language.
    pub fn is_highlighted(&self) -> bool {
        !self.grammar.is_empty()
            || !self.grammar_wasm.is_empty()
            || !self.patterns.is_empty()
            || !self.grammar_source.is_empty()
            || self.providers.iter().any(|p| p == "semanticTokens")
    }
}

impl Default for Language {
    fn default() -> Self {
        Self {
            plugin_id: String::new(),
            id: String::new(),
            name: String::new(),
            extensions: vec![],
            filenames: vec![],
            line_comment: String::new(),
            keywords: vec![],
            patterns: BTreeMap::new(),
            snippets: BTreeMap::new(),
            snippet_file: String::new(),
            snippet_source: String::new(),
            grammar_file: String::new(),
            grammar_source: String::new(),
            providers: vec![],
            targets: vec![],
            priority: 0,
            exclusive: false,
            adapter: String::new(),
            methods: vec![],
            grammar: String::new(),
            grammar_wasm: String::new(),
            query_files: GrammarQueries::default(),
            queries: GrammarQueries::default(),
            tab_size: 4,
            server: false,
            workspace: false,
            index_workspace: false,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Command {
    #[serde(skip)]
    pub plugin_id: String,
    pub id: String,
    pub title: String,
    pub titles: BTreeMap<String, String>,
    pub keybinding: String,
    pub when: Condition,
    pub enable_when: Condition,
}

impl Command {
    pub fn localized_title(&self, locale: &str) -> &str {
        self.titles
            .get(locale)
            .map(String::as_str)
            .unwrap_or(&self.title)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Menu {
    pub command: String,
    pub location: String,
    pub group: String,
    pub order: i32,
    pub when: Condition,
    pub enable_when: Condition,
}

#[derive(Debug, Clone)]
pub struct Action {
    pub command: Command,
    pub enabled: bool,
}

/// Custom extension point. Consumers match both the point and its schema version.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Extension {
    #[serde(skip)]
    pub plugin_id: String,
    pub id: String,
    pub point: String,
    pub version: u32,
    #[serde(default)]
    pub config: Value,
    #[serde(default)]
    pub executable: bool,
}
