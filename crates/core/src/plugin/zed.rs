//! Dual-mode extension manifest detection and unmodified Zed `extension.toml` DTOs.
#[path = "zed_icon_theme.rs"]
mod icon_theme;
#[path = "zed_theme.rs"]
mod theme;
use super::protocol::LanguageBracket;
use super::{
    Extension, GrammarQueries, HOST_API_VERSION, Language, PluginManifest, SCHEMA_VERSION,
};
pub use icon_theme::{
    DirectoryIconSet, FileIconEntry, IconTheme, normalize_icon_rel_path,
    parse_zed_icon_theme_family,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
pub use theme::{
    composite_over, format_hex_rgba, normalize_hex_color, parse_hex_rgba, parse_zed_theme_family,
};

/// Package manifest format detected from `extension.toml` and package layout.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PackageFormat {
    #[default]
    OpenDevEco,
    Zed,
}

/// Top-level keys that belong exclusively to native Open-DevEco manifests.
pub const OPEN_DEVECO_ONLY_KEYS: &[&str] = &[
    "api_version",
    "names",
    "descriptions",
    "publisher",
    "category",
    "license",
    "component",
    "host",
    "permissions",
    "dependencies",
    "commands",
    "menus",
    "action_groups",
    "actionGroups",
    "extensions",
    "settings",
];

/// Top-level keys that identify a Zed `extension.toml` manifest.
pub const ZED_MANIFEST_KEYS: &[&str] = &[
    "authors",
    "lib",
    "icon_themes",
    "snippets",
    "grammars",
    "language_servers",
    "context_servers",
    "slash_commands",
    "indexed_docs_providers",
    "debug_adapters",
    "debug_locators",
    "agent_servers",
    "capabilities",
];

/// Detect whether a package uses native `OpenDevEco` schema or `Zed` schema.
///
/// Any manifest containing `api_version` or Open-DevEco-specific keys is
/// classified as `OpenDevEco` so strict `deny_unknown_fields` errors still
/// surface on typos or mixed fields.
pub fn detect_package_format<'a>(
    keys: impl IntoIterator<Item = &'a str>,
    languages_is_table_array: bool,
    has_zed_wasm: bool,
    has_zed_conventions: bool,
) -> PackageFormat {
    let mut has_open_deveco = languages_is_table_array;
    let mut has_zed_key = false;
    let mut has_zed_shared = false;

    for key in keys {
        if OPEN_DEVECO_ONLY_KEYS.contains(&key) {
            has_open_deveco = true;
        }
        if ZED_MANIFEST_KEYS.contains(&key) {
            has_zed_key = true;
        }
        if matches!(key, "themes" | "languages" | "repository") {
            has_zed_shared = true;
        }
    }

    if has_open_deveco {
        PackageFormat::OpenDevEco
    } else if has_zed_key || has_zed_wasm || has_zed_conventions || has_zed_shared {
        PackageFormat::Zed
    } else {
        PackageFormat::OpenDevEco
    }
}

/// Optional `snippets` field in Zed `extension.toml` (single string or list).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ZedSnippetsPaths {
    Single(String),
    Multiple(Vec<String>),
}

impl ZedSnippetsPaths {
    pub fn as_paths(&self) -> Vec<&str> {
        match self {
            Self::Single(path) => vec![path.as_str()],
            Self::Multiple(paths) => paths.iter().map(String::as_str).collect(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ZedLibManifest {
    pub kind: Option<String>,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZedGrammarManifest {
    pub repository: String,
    #[serde(alias = "commit")]
    pub rev: String,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZedLanguageServerManifest {
    pub name: Option<String>,
    pub language: Option<String>,
    pub languages: Vec<String>,
    pub language_ids: BTreeMap<String, String>,
    pub code_action_kinds: Option<Vec<String>>,
}

impl ZedLanguageServerManifest {
    /// All target language names declared via `language`, `languages`, or `language_ids`.
    pub fn target_languages(&self) -> Vec<&str> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for lang in self
            .language
            .iter()
            .map(String::as_str)
            .chain(self.languages.iter().map(String::as_str))
            .chain(self.language_ids.keys().map(String::as_str))
        {
            if !lang.is_empty() && seen.insert(lang) {
                out.push(lang);
            }
        }
        out
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZedContextServerManifest {
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZedSlashCommandManifest {
    pub description: String,
    pub requires_argument: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZedIndexedDocsProviderManifest {
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZedDebugAdapterManifest {
    pub schema_path: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZedDebugLocatorManifest {
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZedAgentServerTarget {
    pub archive: Option<String>,
    pub cmd: Option<String>,
    pub args: Vec<String>,
    pub sha256: Option<String>,
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZedAgentServerManifest {
    pub name: String,
    pub icon: Option<String>,
    pub targets: BTreeMap<String, ZedAgentServerTarget>,
    pub env: BTreeMap<String, String>,
    pub default_mode: Option<String>,
    pub favorite_models: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZedCapability {
    pub kind: String,
    #[serde(flatten)]
    pub config: BTreeMap<String, Value>,
}

/// Block-comment delimiter pair accepted in Zed `languages/<name>/config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ZedBlockComment {
    Pair(String, String),
    Map { start: String, end: String },
}

impl ZedBlockComment {
    pub fn into_pair(self) -> Option<(String, String)> {
        match self {
            Self::Pair(start, end) | Self::Map { start, end }
                if !start.is_empty() && !end.is_empty() =>
            {
                Some((start, end))
            }
            _ => None,
        }
    }
}

/// Extra word characters accepted as either a list (`["-", "$"]`) or string (`"-$"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ZedWordCharacters {
    List(Vec<String>),
    Text(String),
}

impl ZedWordCharacters {
    pub fn into_chars(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        match self {
            Self::List(items) => {
                for item in items {
                    for ch in item.chars() {
                        if !ch.is_control() && seen.insert(ch) {
                            out.push(ch.to_string());
                        }
                    }
                }
            }
            Self::Text(text) => {
                for ch in text.chars() {
                    if !ch.is_control() && seen.insert(ch) {
                        out.push(ch.to_string());
                    }
                }
            }
        }
        out
    }
}

/// Language metadata parsed from a Zed `languages/<name>/config.toml` file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZedLanguageConfig {
    pub name: String,
    pub grammar: Option<String>,
    pub path_suffixes: Vec<String>,
    pub line_comments: Vec<String>,
    pub block_comment: Option<ZedBlockComment>,
    pub brackets: Vec<LanguageBracket>,
    pub autoclose_before: Option<String>,
    pub collapsed_placeholder: Option<String>,
    pub word_characters: Option<ZedWordCharacters>,
    pub tab_size: Option<u32>,
    pub hard_tabs: Option<bool>,
    pub first_line_pattern: Option<String>,
    pub increase_indent_pattern: Option<String>,
    pub decrease_indent_pattern: Option<String>,
    pub code_fence_block_name: Option<String>,
}

impl ZedLanguageConfig {
    /// Normalize this Zed language config into a host `Language` descriptor.
    pub fn to_language(
        &self,
        id: String,
        plugin_id: String,
        grammar_name: String,
        grammar_wasm: String,
        query_files: GrammarQueries,
    ) -> Language {
        let mut extensions = Vec::new();
        let mut filenames = Vec::new();
        let mut path_suffixes = Vec::new();
        let mut seen_ext = BTreeSet::new();
        let mut seen_files = BTreeSet::new();
        let mut seen_suffixes = BTreeSet::new();
        for suffix in &self.path_suffixes {
            let trimmed = suffix.trim();
            if trimmed.is_empty() || trimmed.contains(['/', '\\']) {
                continue;
            }
            if seen_suffixes.insert(trimmed.to_owned()) {
                path_suffixes.push(trimmed.to_owned());
            }
            if is_filename_suffix(trimmed) {
                if seen_files.insert(trimmed.to_owned()) {
                    filenames.push(trimmed.to_owned());
                }
            } else {
                let lower = trimmed.to_ascii_lowercase();
                if seen_ext.insert(lower.clone()) {
                    extensions.push(trimmed.to_owned());
                }
            }
        }
        let name = if self.name.trim().is_empty() {
            id.clone()
        } else {
            self.name.trim().to_owned()
        };
        let line_comments: Vec<String> = self
            .line_comments
            .iter()
            .filter(|comment| !comment.trim().is_empty())
            .cloned()
            .collect();
        let line_comment = line_comments.first().cloned().unwrap_or_default();
        let block_comment = self
            .block_comment
            .clone()
            .and_then(ZedBlockComment::into_pair);
        let brackets = self
            .brackets
            .iter()
            .filter(|b| !b.start.is_empty() && !b.end.is_empty())
            .cloned()
            .collect();
        let word_characters = self
            .word_characters
            .as_ref()
            .map(ZedWordCharacters::into_chars)
            .unwrap_or_default();
        let tab_size = self.tab_size.unwrap_or(4).clamp(1, 8);
        Language {
            plugin_id,
            id,
            name,
            extensions,
            filenames,
            path_suffixes,
            first_line_pattern: self
                .first_line_pattern
                .as_deref()
                .map(str::trim)
                .unwrap_or_default()
                .to_owned(),
            line_comment,
            line_comments,
            block_comment,
            brackets,
            autoclose_before: self.autoclose_before.clone().unwrap_or_default(),
            collapsed_placeholder: self.collapsed_placeholder.clone().unwrap_or_default(),
            word_characters,
            hard_tabs: self.hard_tabs.unwrap_or(false),
            increase_indent_pattern: self.increase_indent_pattern.clone().unwrap_or_default(),
            decrease_indent_pattern: self.decrease_indent_pattern.clone().unwrap_or_default(),
            code_fence_block_name: self
                .code_fence_block_name
                .as_deref()
                .map(str::trim)
                .unwrap_or_default()
                .to_owned(),
            grammar: grammar_name,
            grammar_wasm,
            query_files,
            tab_size,
            ..Default::default()
        }
    }
}

fn is_filename_suffix(value: &str) -> bool {
    value.contains('.')
        || matches!(
            value,
            "Dockerfile"
                | "Makefile"
                | "Justfile"
                | "Rakefile"
                | "Gemfile"
                | "Procfile"
                | "Brewfile"
                | "Vagrantfile"
                | "BUILD"
                | "WORKSPACE"
        )
}

/// Complete Zed `extension.toml` schema aligned with Zed's extension specification.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ZedExtensionManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub schema_version: Option<u32>,
    pub authors: Vec<String>,
    pub description: Option<String>,
    pub repository: Option<String>,
    pub lib: Option<ZedLibManifest>,
    pub themes: Vec<String>,
    pub icon_themes: Vec<String>,
    pub languages: Vec<String>,
    pub snippets: Option<ZedSnippetsPaths>,
    pub grammars: BTreeMap<String, ZedGrammarManifest>,
    pub language_servers: BTreeMap<String, ZedLanguageServerManifest>,
    pub context_servers: BTreeMap<String, ZedContextServerManifest>,
    pub slash_commands: BTreeMap<String, ZedSlashCommandManifest>,
    pub indexed_docs_providers: BTreeMap<String, ZedIndexedDocsProviderManifest>,
    pub debug_adapters: BTreeMap<String, ZedDebugAdapterManifest>,
    pub debug_locators: BTreeMap<String, ZedDebugLocatorManifest>,
    pub agent_servers: BTreeMap<String, ZedAgentServerManifest>,
    pub capabilities: Vec<ZedCapability>,
}

impl ZedExtensionManifest {
    /// Declared snippet file paths normalized as a slice vector.
    pub fn snippet_paths(&self) -> Vec<&str> {
        self.snippets
            .as_ref()
            .map(ZedSnippetsPaths::as_paths)
            .unwrap_or_default()
    }

    /// True when the manifest declares executable/host-bridged Zed extensions beyond pure assets.
    pub fn has_capability_tables(&self) -> bool {
        self.lib.is_some()
            || !self.language_servers.is_empty()
            || !self.context_servers.is_empty()
            || !self.slash_commands.is_empty()
            || !self.indexed_docs_providers.is_empty()
            || !self.debug_adapters.is_empty()
            || !self.debug_locators.is_empty()
            || !self.agent_servers.is_empty()
            || !self.capabilities.is_empty()
    }

    /// Normalize a parsed Zed manifest into the unified `PluginManifest` representation.
    pub fn into_plugin_manifest(&self) -> Result<PluginManifest, String> {
        match self.schema_version {
            None | Some(0 | 1) => {}
            Some(version) => {
                return Err(format!("Unsupported Zed extension schema {version}"));
            }
        }
        for author in &self.authors {
            if author.chars().any(char::is_control) {
                return Err("Invalid Zed extension author metadata".into());
            }
        }
        let publisher = truncate_utf8(&self.authors.join(", "), 128);
        let description = self
            .description
            .as_deref()
            .map(str::trim)
            .unwrap_or_default()
            .to_owned();
        let repository = self
            .repository
            .as_deref()
            .map(str::trim)
            .unwrap_or_default()
            .to_owned();

        let mut extensions = Vec::new();
        if self.has_capability_tables() {
            let config = serde_json::json!({
                "lib": self.lib,
                "grammars": self.grammars,
                "language_servers": self.language_servers,
                "context_servers": self.context_servers,
                "slash_commands": self.slash_commands,
                "indexed_docs_providers": self.indexed_docs_providers,
                "debug_adapters": self.debug_adapters,
                "debug_locators": self.debug_locators,
                "agent_servers": self.agent_servers,
                "capabilities": self.capabilities,
            });
            extensions.push(Extension {
                plugin_id: self.id.clone(),
                id: format!("{}.zed-capabilities", self.id),
                point: "zed.capabilities".into(),
                version: 1,
                config,
                executable: false,
            });
        }

        Ok(PluginManifest {
            id: self.id.clone(),
            name: self.name.clone(),
            names: BTreeMap::new(),
            descriptions: BTreeMap::new(),
            version: self.version.clone(),
            schema_version: SCHEMA_VERSION,
            api_version: HOST_API_VERSION.to_owned(),
            description,
            publisher,
            category: String::new(),
            license: String::new(),
            repository,
            component: None,
            host: Default::default(),
            permissions: Vec::new(),
            dependencies: Vec::new(),
            commands: Vec::new(),
            menus: Vec::new(),
            action_groups: Vec::new(),
            languages: Vec::new(),
            themes: self.themes.clone(),
            extensions,
            settings: Vec::new(),
            format: PackageFormat::Zed,
            zed: Some(self.clone()),
        })
    }
}

fn truncate_utf8(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    input[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_open_deveco_vs_zed_formats_without_hiding_typos() {
        assert_eq!(
            detect_package_format(
                ["id", "name", "version", "api_version"],
                false,
                false,
                false
            ),
            PackageFormat::OpenDevEco
        );
        assert_eq!(
            detect_package_format(
                ["id", "name", "version", "api_version", "authors"],
                false,
                false,
                false
            ),
            PackageFormat::OpenDevEco
        );
        assert_eq!(
            detect_package_format(["id", "name", "version", "languages"], true, false, false),
            PackageFormat::OpenDevEco
        );
        assert_eq!(
            detect_package_format(
                ["id", "name", "version", "schema_version"],
                false,
                false,
                false
            ),
            PackageFormat::OpenDevEco
        );
        assert_eq!(
            detect_package_format(
                ["id", "name", "version", "schema_version", "authors"],
                false,
                false,
                false
            ),
            PackageFormat::Zed
        );
        assert_eq!(
            detect_package_format(
                ["id", "name", "version", "schema_version"],
                false,
                true,
                false
            ),
            PackageFormat::Zed
        );
        assert_eq!(
            detect_package_format(
                ["id", "name", "version", "schema_version"],
                false,
                false,
                true
            ),
            PackageFormat::Zed
        );
    }

    #[test]
    fn normalizes_zed_manifest_and_language_config_fields() {
        let zed = ZedExtensionManifest {
            id: "rust".into(),
            name: "Rust".into(),
            version: "0.4.2".into(),
            schema_version: Some(1),
            authors: vec!["Alice".into(), "Bob".into()],
            description: Some("Rust support".into()),
            repository: Some("https://github.com/zed-industries/zed".into()),
            lib: Some(ZedLibManifest {
                kind: Some("Rust".into()),
                version: Some("0.1.0".into()),
            }),
            snippets: Some(ZedSnippetsPaths::Single("snippets/rust.json".into())),
            language_servers: BTreeMap::from([(
                "rust-analyzer".into(),
                ZedLanguageServerManifest {
                    name: Some("rust-analyzer".into()),
                    language: Some("Rust".into()),
                    languages: vec!["TOML".into()],
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };
        assert_eq!(zed.snippet_paths(), vec!["snippets/rust.json"]);
        assert_eq!(
            zed.language_servers["rust-analyzer"].target_languages(),
            vec!["Rust", "TOML"]
        );
        let manifest = zed.into_plugin_manifest().unwrap();
        assert_eq!(manifest.format, PackageFormat::Zed);
        assert_eq!(manifest.publisher, "Alice, Bob");
        assert_eq!(manifest.api_version, HOST_API_VERSION);
        assert_eq!(manifest.zed.as_ref().unwrap().id, "rust");

        let lang_cfg = ZedLanguageConfig {
            name: "TOML".into(),
            grammar: Some("toml".into()),
            path_suffixes: vec!["toml".into(), "Cargo.lock".into(), "Makefile".into()],
            line_comments: vec!["# ".into()],
            tab_size: Some(2),
            ..Default::default()
        };
        let lang = lang_cfg.to_language(
            "toml".into(),
            "toml".into(),
            "toml".into(),
            "grammars/toml.wasm".into(),
            GrammarQueries::default(),
        );
        assert_eq!(lang.extensions, vec!["toml"]);
        assert_eq!(lang.filenames, vec!["Cargo.lock", "Makefile"]);
        assert_eq!(lang.line_comment, "# ");
        assert_eq!(lang.tab_size, 2);

        let unsupported_schema = ZedExtensionManifest {
            id: "bad".into(),
            name: "Bad".into(),
            version: "1.0.0".into(),
            schema_version: Some(2),
            ..Default::default()
        };
        assert!(unsupported_schema.into_plugin_manifest().is_err());
    }

    #[test]
    fn zed_language_config_preserves_brackets_block_comment_indents_and_fence() {
        let cfg = ZedLanguageConfig {
            name: "Zig".into(),
            grammar: Some("zig".into()),
            path_suffixes: vec!["zig".into(), "zon".into(), "build.zig".into()],
            line_comments: vec!["// ".into(), "/// ".into()],
            block_comment: Some(ZedBlockComment::Pair("/*".into(), "*/".into())),
            brackets: vec![
                LanguageBracket {
                    start: "{".into(),
                    end: "}".into(),
                    close: true,
                    newline: true,
                    not_in: vec![],
                },
                LanguageBracket {
                    start: "\"".into(),
                    end: "\"".into(),
                    close: true,
                    newline: false,
                    not_in: vec!["string".into()],
                },
            ],
            autoclose_before: Some(";.,}])".into()),
            collapsed_placeholder: Some("...".into()),
            word_characters: Some(ZedWordCharacters::List(vec!["@".into(), "_".into()])),
            tab_size: Some(4),
            hard_tabs: Some(true),
            first_line_pattern: Some(r"^#!.*\bzig\b".into()),
            increase_indent_pattern: Some(r"\{[^}]*$".into()),
            decrease_indent_pattern: Some(r"^\s*\}".into()),
            code_fence_block_name: Some("zig".into()),
        };
        let lang = cfg.to_language(
            "zig".into(),
            "org.zig".into(),
            "zig".into(),
            "grammars/zig.wasm".into(),
            GrammarQueries::default(),
        );
        assert_eq!(lang.extensions, vec!["zig", "zon"]);
        assert_eq!(lang.filenames, vec!["build.zig"]);
        assert_eq!(lang.path_suffixes, vec!["zig", "zon", "build.zig"]);
        assert_eq!(lang.effective_line_comments(), vec!["// ", "/// "]);
        assert_eq!(lang.block_comment, Some(("/*".into(), "*/".into())));
        assert_eq!(lang.brackets.len(), 2);
        assert_eq!(lang.brackets[1].not_in, vec!["string"]);
        assert_eq!(lang.autoclose_before, ";.,}])");
        assert_eq!(lang.collapsed_placeholder, "...");
        assert_eq!(lang.word_characters, vec!["@", "_"]);
        assert!(lang.hard_tabs);
        assert_eq!(lang.first_line_pattern, r"^#!.*\bzig\b");
        assert_eq!(lang.increase_indent_pattern, r"\{[^}]*$");
        assert_eq!(lang.decrease_indent_pattern, r"^\s*\}");
        assert_eq!(lang.code_fence_block_name, "zig");
    }
}
