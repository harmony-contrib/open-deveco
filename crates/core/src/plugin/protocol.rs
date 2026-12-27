use super::Condition;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// ABI major and host protocol version negotiated with the manifest.
pub const API_VERSION: &str = "1";
pub const HOST_API_VERSION: &str = "1.7.0";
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
    /// Authorized for the active project or globally, even while waiting for a dependency.
    pub authorized: bool,
    /// Authorized for every project by the global grant.
    pub global_authorized: bool,
    /// Explicitly authorized for the active project by a per-project grant.
    pub workspace_authorized: bool,
    /// Number of projects holding an explicit per-project grant. Global
    /// authorization is not counted here because it covers every project.
    pub workspace_grants: usize,
    /// Authorized in the active project only and in no other project.
    pub workspace_only: bool,
    pub dependencies: Vec<Dependency>,
    /// Authorized and all required dependencies are active.
    pub enabled: bool,
    /// Installed from a verified source, pinned to its signing key.
    pub signed: bool,
    /// Embedded by the host. Can be disabled but not overwritten.
    pub builtin: bool,
    pub host: super::host::HostOptions,
    pub permissions: Vec<String>,
    pub error: Option<String>,
    pub settings: Vec<Setting>,
    /// Effective values in the active workspace (global layer plus overrides).
    pub values: BTreeMap<String, Value>,
    /// Effective values of the device-wide (global) layer.
    pub global_values: BTreeMap<String, Value>,
    /// Explicit overrides saved in the active workspace's `.open-deveco/plugin-settings.json`.
    pub workspace_values: BTreeMap<String, Value>,
}

/// Settings layers supported by the host. Workspace values are team-owned
/// overrides stored in the project directory and always win over global values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingScope {
    #[default]
    Global,
    Workspace,
}

impl PluginInfo {
    /// True when any global or per-project grant currently exists, even if
    /// the active project is not among the granted projects.
    pub fn has_authorization(&self) -> bool {
        self.global_authorized || self.workspace_grants > 0
    }

    /// Per-project grants held by projects other than the active one.
    pub fn other_workspace_grants(&self) -> usize {
        self.workspace_grants
            .saturating_sub(usize::from(self.workspace_authorized))
    }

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

/// One manifest preference. The default value (or an explicit `kind`)
/// determines the type. Boolean, signed integer, floating-point, UTF-8 string
/// and homogeneous array values are supported. `format = "password"` masks
/// input, while `file`/`folder`/`path` render a native path picker.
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
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    /// Optional explicit kind. Inferred from `default` when omitted.
    #[serde(default)]
    pub kind: Option<SettingType>,
    /// Element kind for array settings. Inferred from the first default value
    /// or string when `choices` is present.
    #[serde(default)]
    pub items: Option<SettingType>,
    #[serde(default)]
    pub min_items: Option<u32>,
    #[serde(default)]
    pub max_items: Option<u32>,
    #[serde(default)]
    pub format: SettingFormat,
    /// Optional section (Configurable group) identifier and localized label.
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub section_titles: BTreeMap<String, String>,
    /// Optional sub-section inside a section.
    #[serde(default)]
    pub subsection: String,
    #[serde(default)]
    pub subsection_titles: BTreeMap<String, String>,
    /// Ordering within a section and the settings tree.
    #[serde(default)]
    pub order: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingType {
    Boolean,
    Integer,
    Float,
    String,
    Array,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingFormat {
    #[default]
    Text,
    Password,
    File,
    Folder,
    Path,
}

impl SettingFormat {
    /// Some(true) for folder pickers, Some(false) for file pickers.
    pub fn picker(self) -> Option<bool> {
        match self {
            Self::File => Some(false),
            Self::Folder | Self::Path => Some(true),
            Self::Text | Self::Password => None,
        }
    }
}

impl Setting {
    pub fn localized_title(&self, locale: &str) -> &str {
        self.titles
            .get(locale)
            .map(String::as_str)
            .unwrap_or(&self.title)
    }

    pub fn localized_section(&self, locale: &str) -> &str {
        self.section_titles
            .get(locale)
            .map(String::as_str)
            .filter(|label| !label.trim().is_empty())
            .unwrap_or(&self.section)
    }

    pub fn localized_subsection(&self, locale: &str) -> &str {
        self.subsection_titles
            .get(locale)
            .map(String::as_str)
            .filter(|label| !label.trim().is_empty())
            .unwrap_or(&self.subsection)
    }

    /// Resolve the value kind, honoring an explicit declaration when present.
    pub fn value_type(&self) -> Result<SettingType, String> {
        if let Some(kind) = self.kind {
            return Ok(kind);
        }
        infer_type(&self.default).ok_or_else(|| "unsupported default type".into())
    }

    fn element_type(&self, default: &Value) -> Result<SettingType, String> {
        if let Some(kind) = self.items {
            if kind == SettingType::Array {
                return Err("array items cannot themselves be arrays".into());
            }
            return Ok(kind);
        }
        let Some(values) = default.as_array() else {
            return Err("expected an array".into());
        };
        if let Some(first) = values.first() {
            return infer_type(first).ok_or_else(|| "unsupported array item type".into());
        }
        if !self.choices.is_empty() {
            return Ok(SettingType::String);
        }
        Err("empty array settings require choices or an items type".into())
    }

    fn validate_scalar(&self, kind: SettingType, value: &Value) -> Result<(), String> {
        let problem = match kind {
            SettingType::Boolean => (!value.is_boolean()).then_some("expected a boolean"),
            SettingType::Integer => match value.as_i64() {
                None => Some("expected a signed integer"),
                Some(n)
                    if self.min.is_some_and(|lo| (n as f64) < lo)
                        || self.max.is_some_and(|hi| (n as f64) > hi) =>
                {
                    Some("integer outside the declared range")
                }
                _ => None,
            },
            SettingType::Float => match value.as_f64() {
                None => Some("expected a number"),
                Some(n) if !n.is_finite() => Some("expected a finite number"),
                Some(n)
                    if self.min.is_some_and(|lo| n < lo) || self.max.is_some_and(|hi| n > hi) =>
                {
                    Some("number outside the declared range")
                }
                _ => None,
            },
            SettingType::String => match value.as_str() {
                None => Some("expected a string"),
                Some(s) if s.len() > 4096 => Some("string exceeds 4096 bytes"),
                Some(s) if !self.choices.is_empty() && !self.choices.iter().any(|v| v == s) => {
                    Some("value is not one of the declared choices")
                }
                _ => None,
            },
            SettingType::Array => return Err("nested arrays are not supported".into()),
        };
        match problem {
            None => Ok(()),
            Some(message) => Err(message.to_owned()),
        }
    }

    fn validate_value(&self, value: &Value) -> Result<(), String> {
        let kind = self.value_type()?;
        if kind != SettingType::Array {
            return self.validate_scalar(kind, value);
        }
        let values = value.as_array().ok_or("expected an array")?;
        let min = self.min_items.unwrap_or(0) as usize;
        let max = self.max_items.unwrap_or(64) as usize;
        if values.len() < min || values.len() > max {
            return Err(format!("expected between {min} and {max} items"));
        }
        let item = self.element_type(&self.default)?;
        for entry in values {
            self.validate_scalar(item, entry)?;
        }
        Ok(())
    }

    pub fn validate(&self, value: &Value) -> Result<(), String> {
        match self.validate_value(value) {
            Ok(()) => Ok(()),
            Err(message) => Err(format!("Setting {}: {message}", self.key)),
        }
    }

    /// Validate the schema itself (not a user value). The manifest loader also
    /// validates keys, titles and localized metadata.
    pub fn validate_schema(&self) -> Result<(), String> {
        let type_problem: Option<String> = if self.min.zip(self.max).is_some_and(|(lo, hi)| lo > hi)
        {
            Some("minimum exceeds maximum".into())
        } else if [self.min, self.max]
            .into_iter()
            .flatten()
            .any(|n| !n.is_finite())
        {
            Some("numeric bounds must be finite".into())
        } else if self
            .min_items
            .zip(self.max_items)
            .is_some_and(|(lo, hi)| lo > hi)
        {
            Some("minimum item count exceeds maximum".into())
        } else if self.max_items.is_some_and(|n| n > 64) {
            Some("maximum item count exceeds 64".into())
        } else if (self.min.is_some() || self.max.is_some())
            && !(match self.value_type() {
                Ok(SettingType::Integer | SettingType::Float) => true,
                Ok(SettingType::Array) => matches!(
                    self.element_type(&self.default),
                    Ok(SettingType::Integer | SettingType::Float)
                ),
                _ => false,
            })
        {
            Some("numeric bounds require an integer or float setting".into())
        } else if !self.choices.is_empty()
            && !matches!(
                self.value_type(),
                Ok(SettingType::String | SettingType::Array)
            )
        {
            Some("choices require a string or array setting".into())
        } else {
            match self.value_type() {
                Err(message) => Some(message),
                Ok(SettingType::Integer) => {
                    if [self.min, self.max]
                        .into_iter()
                        .flatten()
                        .any(|n| n.fract() != 0.0)
                    {
                        Some("integer bounds must be whole numbers".into())
                    } else {
                        self.validate_value(&self.default).err()
                    }
                }
                Ok(SettingType::Array) => match self.element_type(&self.default) {
                    Err(message) => Some(message),
                    Ok(item) => {
                        if matches!(
                            item,
                            SettingType::Boolean | SettingType::Integer | SettingType::Float
                        ) && !self.choices.is_empty()
                        {
                            Some("choices require string array items".into())
                        } else {
                            self.validate_value(&self.default).err()
                        }
                    }
                },
                Ok(_) => self.validate_value(&self.default).err(),
            }
        };
        match type_problem {
            None => Ok(()),
            Some(message) => Err(format!("Setting {}: {message}", self.key)),
        }
    }

    /// Best-effort migration of a saved override against a newer schema.
    /// Compatible values are preserved, numeric values are clamped into the
    /// new range, and invalid/removed fields fall back to the new default.
    pub fn migrate(&self, value: &Value) -> Option<Value> {
        let kind = self.value_type().ok()?;
        match kind {
            SettingType::Array => {
                let values = value.as_array()?;
                let item = self.element_type(&self.default).ok()?;
                let mut migrated = Vec::with_capacity(values.len());
                for entry in values {
                    if let Some(kept) = self.migrate_scalar(item, entry) {
                        migrated.push(kept);
                    }
                }
                if migrated.len() < self.min_items.unwrap_or(0) as usize {
                    return None;
                }
                let max = self.max_items.unwrap_or(64) as usize;
                if migrated.len() > max {
                    migrated.truncate(max);
                }
                Some(Value::Array(migrated))
            }
            _ => self.migrate_scalar(kind, value),
        }
    }

    fn migrate_scalar(&self, kind: SettingType, value: &Value) -> Option<Value> {
        match kind {
            SettingType::Boolean => value.is_boolean().then(|| value.clone()),
            SettingType::Integer => {
                let mut n = value.as_i64().or_else(|| {
                    value
                        .as_f64()
                        .filter(|v| {
                            v.is_finite()
                                && v.fract() == 0.0
                                && *v >= i64::MIN as f64
                                && *v <= i64::MAX as f64
                        })
                        .map(|v| v as i64)
                })?;
                if let Some(lo) = self.min {
                    n = n.max(lo.ceil() as i64);
                }
                if let Some(hi) = self.max {
                    n = n.min(hi.floor() as i64);
                }
                Some(n.into())
            }
            SettingType::Float => {
                let mut n = value.as_f64()?;
                if !n.is_finite() {
                    return None;
                }
                if let Some(lo) = self.min {
                    n = n.max(lo);
                }
                if let Some(hi) = self.max {
                    n = n.min(hi);
                }
                Some(n.into())
            }
            SettingType::String => {
                let s = value.as_str()?;
                if s.len() > 4096 {
                    return None;
                }
                if !self.choices.is_empty() && !self.choices.iter().any(|v| v == s) {
                    return None;
                }
                Some(value.clone())
            }
            SettingType::Array => None,
        }
    }
}

fn infer_type(value: &Value) -> Option<SettingType> {
    match value {
        Value::Bool(_) => Some(SettingType::Boolean),
        Value::Number(number) if number.is_i64() || number.is_u64() => Some(SettingType::Integer),
        Value::Number(_) => Some(SettingType::Float),
        Value::String(_) => Some(SettingType::String),
        Value::Array(_) => Some(SettingType::Array),
        _ => None,
    }
}

/// Appearance classification declared by a plugin theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeAppearance {
    Light,
    Dark,
}

/// Font slant style declared by a plugin syntax highlight rule.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeFontStyle {
    #[default]
    Normal,
    Italic,
    Oblique,
}

/// Rich syntax highlight styling for an individual capture or scope.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeSyntaxStyle {
    pub color: Option<String>,
    pub background_color: Option<String>,
    pub font_style: Option<ThemeFontStyle>,
    pub font_weight: Option<u16>,
}

/// Collaborative user cursor and selection highlight colors.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemePlayerColor {
    pub cursor: Option<String>,
    pub background: Option<String>,
    pub selection: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    #[serde(skip)]
    pub plugin_id: String,
    pub id: String,
    pub name: String,
    pub appearance: Option<ThemeAppearance>,
    pub colors: BTreeMap<String, String>,
    pub syntax: BTreeMap<String, String>,
    pub syntax_styles: BTreeMap<String, ThemeSyntaxStyle>,
    pub ansi: Vec<String>,
    pub players: Vec<ThemePlayerColor>,
    pub accents: Vec<String>,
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
    pub tasks: String,
    pub overrides: String,
    pub redactions: String,
}

fn default_true() -> bool {
    true
}

/// Bracket / auto-close delimiter rule aligned with Zed `languages/*/config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LanguageBracket {
    pub start: String,
    pub end: String,
    #[serde(default = "default_true")]
    pub close: bool,
    #[serde(default = "default_true")]
    pub newline: bool,
    pub not_in: Vec<String>,
}

impl Default for LanguageBracket {
    fn default() -> Self {
        Self {
            start: String::new(),
            end: String::new(),
            close: true,
            newline: true,
            not_in: Vec::new(),
        }
    }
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
    pub path_suffixes: Vec<String>,
    pub first_line_pattern: String,
    pub line_comment: String,
    pub line_comments: Vec<String>,
    pub block_comment: Option<(String, String)>,
    pub brackets: Vec<LanguageBracket>,
    pub autoclose_before: String,
    pub collapsed_placeholder: String,
    pub word_characters: Vec<String>,
    pub hard_tabs: bool,
    pub increase_indent_pattern: String,
    pub decrease_indent_pattern: String,
    pub code_fence_block_name: String,
    pub keywords: Vec<String>,
    pub patterns: BTreeMap<String, String>,
    pub snippets: BTreeMap<String, String>,
    pub snippet_file: String,
    pub extra_snippet_files: Vec<String>,
    #[serde(skip)]
    pub snippet_source: String,
    #[serde(skip)]
    pub extra_snippet_sources: Vec<String>,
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

    /// Configured line-comment prefixes in declaration order.
    pub fn effective_line_comments(&self) -> Vec<&str> {
        let mut out: Vec<&str> = self
            .line_comments
            .iter()
            .map(String::as_str)
            .filter(|c| !c.trim().is_empty())
            .collect();
        if !self.line_comment.trim().is_empty() && !out.contains(&self.line_comment.as_str()) {
            out.insert(0, self.line_comment.as_str());
        }
        out
    }

    /// All JSON snippet payloads discovered for this language (`snippet_source` + extras).
    pub fn all_snippet_sources(&self) -> Vec<&str> {
        let mut out = Vec::new();
        if !self.snippet_source.trim().is_empty() {
            out.push(self.snippet_source.as_str());
        }
        for source in &self.extra_snippet_sources {
            if !source.trim().is_empty() {
                out.push(source.as_str());
            }
        }
        out
    }

    /// Whether this language exposes inline, primary file, or auxiliary snippet files.
    pub fn has_snippet_resources(&self) -> bool {
        !self.snippets.is_empty()
            || !self.snippet_source.trim().is_empty()
            || self
                .extra_snippet_sources
                .iter()
                .any(|s| !s.trim().is_empty())
    }

    /// Register a bracket delimiter rule without naming internal DTO fields directly.
    pub fn push_bracket(
        &mut self,
        start: impl Into<String>,
        end: impl Into<String>,
        close: bool,
        newline: bool,
        not_in: Vec<String>,
    ) {
        self.brackets.push(LanguageBracket {
            start: start.into(),
            end: end.into(),
            close,
            newline,
            not_in,
        });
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
            path_suffixes: vec![],
            first_line_pattern: String::new(),
            line_comment: String::new(),
            line_comments: vec![],
            block_comment: None,
            brackets: vec![],
            autoclose_before: String::new(),
            collapsed_placeholder: String::new(),
            word_characters: vec![],
            hard_tabs: false,
            increase_indent_pattern: String::new(),
            decrease_indent_pattern: String::new(),
            code_fence_block_name: String::new(),
            keywords: vec![],
            patterns: BTreeMap::new(),
            snippets: BTreeMap::new(),
            snippet_file: String::new(),
            extra_snippet_files: vec![],
            snippet_source: String::new(),
            extra_snippet_sources: vec![],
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
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub descriptions: BTreeMap<String, String>,
    /// Optional Lucide icon name from the host vocabulary.
    #[serde(default)]
    pub icon: String,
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

    pub fn localized_description(&self, locale: &str) -> &str {
        self.descriptions
            .get(locale)
            .map(String::as_str)
            .unwrap_or(&self.description)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Menu {
    pub command: String,
    pub location: String,
    pub group: String,
    pub order: i32,
    /// Optional enclosing `ActionGroup` ID created by the same plugin.
    pub parent: String,
    /// Overrides the command title inside a submenu when set.
    pub title: String,
    pub titles: BTreeMap<String, String>,
    pub when: Condition,
    pub enable_when: Condition,
}

impl Menu {
    pub fn localized_title<'a>(&'a self, locale: &str, fallback: &'a str) -> &'a str {
        self.titles
            .get(locale)
            .map(String::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(if self.title.trim().is_empty() {
                fallback
            } else {
                &self.title
            })
    }
}

/// A named submenu in a menu location. Groups can nest through `parent`, which
/// must reference another group declared by the same plugin.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ActionGroup {
    #[serde(skip)]
    pub plugin_id: String,
    pub id: String,
    pub title: String,
    pub titles: BTreeMap<String, String>,
    #[serde(default)]
    pub icon: String,
    pub location: String,
    /// Optional parent group ID for nested submenus.
    pub parent: String,
    pub group: String,
    pub order: i32,
    pub when: Condition,
    pub enable_when: Condition,
}

impl ActionGroup {
    pub fn localized_title(&self, locale: &str) -> &str {
        self.titles
            .get(locale)
            .map(String::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(&self.title)
    }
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

#[cfg(test)]
mod tests {
    use super::PluginInfo;

    #[test]
    fn authorization_counts_distinguish_current_global_and_other_projects() {
        let mut plugin = PluginInfo::default();
        assert!(!plugin.has_authorization());
        assert_eq!(plugin.other_workspace_grants(), 0);

        plugin.workspace_authorized = true;
        plugin.workspace_grants = 1;
        assert!(plugin.has_authorization());
        assert_eq!(plugin.other_workspace_grants(), 0);

        plugin.workspace_grants = 3;
        assert_eq!(plugin.other_workspace_grants(), 2);

        plugin.workspace_authorized = false;
        plugin.workspace_grants = 2;
        assert!(plugin.has_authorization());
        assert_eq!(plugin.other_workspace_grants(), 2);

        plugin.global_authorized = true;
        plugin.workspace_grants = 0;
        assert!(plugin.has_authorization());
        assert_eq!(plugin.other_workspace_grants(), 0);
    }
}
