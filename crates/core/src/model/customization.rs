//! Portable editor preferences. Templates are plain text, never scripts or paths.
use serde::{Deserialize, Deserializer, Serialize};

use super::templates::PostfixTemplate;

/// Selected context matching every editor language.
pub const EVERYWHERE_CONTEXT: &str = "*";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomizationPreferences {
    pub colors: Vec<EditorTint>,
    pub live_templates: LiveTemplates,
    /// User-defined postfix templates appended to the built-in provider.
    pub postfix_templates: Vec<PostfixTemplate>,
    pub file_templates: FileTemplates,
    /// None keeps the original, project-specific marker configuration.
    pub todo: Option<TodoRules>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditorTint {
    /// A grammar id, or the empty string for the shared editor palette.
    pub language: String,
    pub role: String,
    pub color: String,
    #[serde(default)]
    pub background: String,
    #[serde(default)]
    pub stripe: String,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub underline: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExpansionKey {
    #[default]
    Tab,
    Space,
    Enter,
}

/// The display name of the default group created for a template context.
pub fn default_group_name(language: &str) -> String {
    match language {
        "" => "General".into(),
        "arkts" => "ArkTS".into(),
        "typescript" => "TypeScript".into(),
        "javascript" => "JavaScript".into(),
        "cpp" => "C++".into(),
        "rust" => "Rust".into(),
        "cangjie" => "Cangjie".into(),
        other => other.into(),
    }
}

/// A user-defined `$NAME$` placeholder configured for a live template.
/// `default` is substituted into the template text while the variables are
/// ordered by their position in [`LiveTemplate::variables`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveTemplateVariable {
    pub name: String,
    pub default: String,
}

/// Named placeholders supplied by the editor or language service rather than
/// defined per template. They are never offered in the variables editor.
const BUILTIN_LIVE_TEMPLATE_VARIABLES: [&str; 5] = [
    "SELECTION",
    "CLASS_NAME",
    "FILE_NAME",
    "NAME",
    "PROJECT_NAME",
];

fn is_reserved_variable(name: &str) -> bool {
    name == "END" || BUILTIN_LIVE_TEMPLATE_VARIABLES.contains(&name)
}

fn variable_name_len(bytes: &[u8]) -> Option<usize> {
    let first = *bytes.first()?;
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return None;
    }
    let mut len = 1;
    while let Some(byte) = bytes.get(len)
        && (byte.is_ascii_alphanumeric() || *byte == b'_')
    {
        len += 1;
    }
    Some(len)
}

/// Whether `name` can be used as a user-defined template variable name.
pub fn valid_template_variable_name(name: &str) -> bool {
    !name.is_empty()
        && variable_name_len(name.as_bytes()) == Some(name.len())
        && !is_reserved_variable(name)
}

/// Unique user-defined variables in first-appearance order. `$END$`, built-in
/// runtime variables, escaped dollars and `${n:...}` placeholders are ignored.
pub fn template_variables(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    for token in variable_tokens(text) {
        if !names.iter().any(|name| name == &token.name) {
            names.push(token.name);
        }
    }
    names
}

/// Whether `text` ends in a partially typed `$NAME` or `${NAME` token.
fn has_incomplete_template_variable(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                if bytes
                    .get(i + 1)
                    .is_some_and(|next| matches!(*next, b'$' | b'\\' | b'}'))
                {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            b'$' => {
                if bytes.get(i + 1) == Some(&b'$') {
                    i += 2;
                    continue;
                }
                if bytes.get(i + 1) == Some(&b'{') {
                    let start = i + 2;
                    if start >= bytes.len() {
                        return true;
                    }
                    if let Some(len) = variable_name_len(bytes.get(start..).unwrap_or_default()) {
                        let name_end = start + len;
                        if bytes.get(name_end) == Some(&b'}') {
                            i = name_end + 1;
                            continue;
                        }
                        return true;
                    }
                } else {
                    let start = i + 1;
                    if start >= bytes.len() {
                        return true;
                    }
                    if let Some(len) = variable_name_len(bytes.get(start..).unwrap_or_default()) {
                        let name_end = start + len;
                        if bytes.get(name_end) == Some(&b'$') {
                            i = name_end + 1;
                            continue;
                        }
                        return true;
                    }
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    false
}

/// Merge configured definitions with the variables currently present in the
/// body. Configured order and defaults survive body edits; removed variables
/// are dropped and newly added variables append in body order.
pub fn effective_template_variables(
    text: &str,
    configured: &[LiveTemplateVariable],
) -> Vec<LiveTemplateVariable> {
    let detected = template_variables(text);
    // Clearing or partially typing a variable while editing should not
    // discard the configured defaults; once the edit settles, removed
    // variables are dropped as usual.
    if detected.is_empty() && (text.trim().is_empty() || has_incomplete_template_variable(text)) {
        let mut kept = Vec::new();
        for variable in configured {
            if valid_template_variable_name(&variable.name)
                && !kept
                    .iter()
                    .any(|existing: &LiveTemplateVariable| existing.name == variable.name)
            {
                kept.push(variable.clone());
            }
        }
        return kept;
    }
    let mut result: Vec<LiveTemplateVariable> = Vec::new();
    for variable in configured {
        if detected.contains(&variable.name)
            && valid_template_variable_name(&variable.name)
            && !result.iter().any(|existing| existing.name == variable.name)
        {
            result.push(variable.clone());
        }
    }
    for name in detected {
        if !result.iter().any(|existing| existing.name == name) {
            result.push(LiveTemplateVariable {
                name,
                default: String::new(),
            });
        }
    }
    result
}

/// Validate variable definitions for persistence and dialog confirmation.
pub fn valid_template_variables(variables: &[LiveTemplateVariable]) -> bool {
    let mut seen = std::collections::HashSet::new();
    variables.iter().all(|variable| {
        valid_template_variable_name(&variable.name) && seen.insert(variable.name.as_str())
    })
}

struct VariableToken {
    start: usize,
    end: usize,
    name: String,
}

fn variable_tokens(text: &str) -> Vec<VariableToken> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                if bytes
                    .get(i + 1)
                    .is_some_and(|next| matches!(*next, b'$' | b'\\' | b'}'))
                {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            b'$' => {
                if bytes.get(i + 1) == Some(&b'$') {
                    i += 2;
                    continue;
                }
                if bytes.get(i + 1) == Some(&b'{') {
                    let start = i + 2;
                    if let Some(len) = variable_name_len(bytes.get(start..).unwrap_or_default()) {
                        let name_end = start + len;
                        if bytes.get(name_end) == Some(&b'}') {
                            let name = &text[start..name_end];
                            if !is_reserved_variable(name) {
                                tokens.push(VariableToken {
                                    start: i,
                                    end: name_end + 1,
                                    name: name.to_owned(),
                                });
                            }
                            i = name_end + 1;
                            continue;
                        }
                    }
                } else {
                    let start = i + 1;
                    if let Some(len) = variable_name_len(bytes.get(start..).unwrap_or_default()) {
                        let name_end = start + len;
                        if bytes.get(name_end) == Some(&b'$') {
                            let name = &text[start..name_end];
                            if !is_reserved_variable(name) {
                                tokens.push(VariableToken {
                                    start: i,
                                    end: name_end + 1,
                                    name: name.to_owned(),
                                });
                            }
                            i = name_end + 1;
                            continue;
                        }
                    }
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    tokens
}

/// Rename variable tokens in one pass, preserving escapes and `${NAME}` form.
/// Unknown or reserved tokens are left untouched.
pub fn rename_template_variables(text: &str, renames: &[(String, String)]) -> String {
    if renames.is_empty() {
        return text.to_owned();
    }
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for token in variable_tokens(text) {
        let Some((_, new_name)) = renames.iter().find(|(old, _)| *old == token.name) else {
            continue;
        };
        output.push_str(&text[cursor..token.start]);
        if text.as_bytes().get(token.start + 1) == Some(&b'{') {
            output.push_str("${");
            output.push_str(new_name);
            output.push('}');
        } else {
            output.push('$');
            output.push_str(new_name);
            output.push('$');
        }
        cursor = token.end;
    }
    output.push_str(&text[cursor..]);
    output
}

/// A user-named folder in the Live Templates tree. Its name is independent
/// of the language contexts of the templates it contains.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveTemplateGroup {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LiveTemplate {
    pub group: String,
    /// Selected contexts. Empty means the template is not applicable anywhere;
    /// [`EVERYWHERE_CONTEXT`] alone means it applies to every language.
    pub contexts: Vec<String>,
    pub abbreviation: String,
    pub description: String,
    pub text: String,
    pub enabled: bool,
    pub key: Option<ExpansionKey>,
    /// Reformat the expanded text with the document's code style.
    pub reformat: bool,
    /// Configured `$NAME$` defaults and dock order. Empty entries are derived
    /// from `text` when the template is edited or expanded.
    pub variables: Vec<LiveTemplateVariable>,
}
impl Default for LiveTemplate {
    fn default() -> Self {
        Self {
            group: String::new(),
            contexts: Vec::new(),
            abbreviation: String::new(),
            description: String::new(),
            text: String::new(),
            enabled: true,
            key: None,
            reformat: false,
            variables: Vec::new(),
        }
    }
}
impl LiveTemplate {
    /// Whether this template is offered in an editor whose language id is `language`.
    pub fn applies_to(&self, language: &str) -> bool {
        self.contexts
            .iter()
            .any(|context| context == EVERYWHERE_CONTEXT || context == language)
    }
}
/// Read existing single-language templates as a one-item context list.
#[derive(Deserialize)]
#[serde(default)]
struct LiveTemplateWire {
    group: Option<String>,
    contexts: Option<Vec<String>>,
    language: Option<String>,
    abbreviation: String,
    description: String,
    text: String,
    enabled: bool,
    key: Option<ExpansionKey>,
    reformat: bool,
    variables: Vec<LiveTemplateVariable>,
}
impl Default for LiveTemplateWire {
    fn default() -> Self {
        Self {
            group: None,
            contexts: None,
            language: None,
            abbreviation: String::new(),
            description: String::new(),
            text: String::new(),
            enabled: true,
            key: None,
            reformat: false,
            variables: Vec::new(),
        }
    }
}
fn normalize_contexts(contexts: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut normalized = Vec::new();
    for context in contexts {
        let context = if context.is_empty() {
            EVERYWHERE_CONTEXT.to_owned()
        } else {
            context
        };
        if context == EVERYWHERE_CONTEXT {
            return vec![EVERYWHERE_CONTEXT.to_owned()];
        }
        if !normalized.contains(&context) {
            normalized.push(context);
        }
    }
    normalized
}
impl<'de> Deserialize<'de> for LiveTemplate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = LiveTemplateWire::deserialize(deserializer)?;
        let legacy_language = wire.language.clone();
        let contexts = match (wire.contexts, wire.language) {
            (Some(contexts), _) => normalize_contexts(contexts),
            (None, Some(language)) => normalize_contexts([language]),
            (None, None) => Vec::new(),
        };
        let group = match wire.group {
            Some(group) => group,
            None => {
                let primary = legacy_language
                    .as_deref()
                    .or_else(|| {
                        contexts
                            .iter()
                            .map(String::as_str)
                            .find(|context| *context != EVERYWHERE_CONTEXT)
                    })
                    .unwrap_or("");
                default_group_name(primary)
            }
        };
        Ok(Self {
            group,
            contexts,
            abbreviation: wire.abbreviation,
            description: wire.description,
            text: wire.text,
            enabled: wire.enabled,
            key: wire.key,
            reformat: wire.reformat,
            variables: wire.variables,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LiveTemplates {
    pub key: ExpansionKey,
    pub groups: Vec<LiveTemplateGroup>,
    pub items: Vec<LiveTemplate>,
}
impl LiveTemplates {
    /// A built-in default is identified by its original contexts and
    /// abbreviation; edits to its text, description, group, key, variables or
    /// enabled flag do not make it a different template.
    fn is_builtin_default(item: &LiveTemplate, default: &LiveTemplate) -> bool {
        item.contexts == default.contexts && item.abbreviation == default.abbreviation
    }

    /// Whether every built-in default template is still present. Restoring is
    /// a no-op in that case.
    pub fn has_all_defaults(&self) -> bool {
        Self::default().items.iter().all(|default| {
            self.items
                .iter()
                .any(|item| Self::is_builtin_default(item, default))
        })
    }

    /// Append only built-in groups and templates that are missing. Existing
    /// entries, including user-edited defaults and custom templates, and their
    /// groups, contexts, variables and ordering stay untouched.
    pub fn restore_missing_defaults(&mut self) {
        let defaults = Self::default();
        for group in defaults.groups {
            if !self
                .groups
                .iter()
                .any(|existing| existing.name == group.name)
            {
                self.groups.push(group);
            }
        }
        for item in defaults.items {
            if !self
                .items
                .iter()
                .any(|existing| Self::is_builtin_default(existing, &item))
            {
                self.items.push(item);
            }
        }
    }
}

impl Default for LiveTemplates {
    fn default() -> Self {
        let items: Vec<LiveTemplate> = [
            ("arkts", "logd", "console.debug($END$)"),
            ("arkts", "arkrow", "Row() {\n  $END$\n}"),
            ("typescript", "clog", "console.log($END$)"),
            ("cpp", "cout", "std::cout << $END$ << std::endl;"),
            ("rust", "prln", "println!(\"$END$\");"),
        ]
        .into_iter()
        .map(|(language, abbreviation, text)| LiveTemplate {
            group: default_group_name(language),
            contexts: vec![language.into()],
            abbreviation: abbreviation.into(),
            text: text.into(),
            ..Default::default()
        })
        .collect();
        let mut groups: Vec<LiveTemplateGroup> = Vec::new();
        for item in &items {
            if !groups.iter().any(|group| group.name == item.group) {
                groups.push(LiveTemplateGroup {
                    name: item.group.clone(),
                });
            }
        }
        Self {
            key: ExpansionKey::Tab,
            groups,
            items,
        }
    }
}

impl<'de> Deserialize<'de> for LiveTemplates {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Raw {
            key: Option<ExpansionKey>,
            groups: Option<Vec<LiveTemplateGroup>>,
            items: Option<Vec<LiveTemplate>>,
        }
        let raw = Raw::deserialize(deserializer)?;
        let defaults = LiveTemplates::default();
        let key = raw.key.unwrap_or(defaults.key);
        let mut groups = raw.groups.unwrap_or_default();
        let mut items = raw.items.unwrap_or(defaults.items);
        // Older preferences grouped templates implicitly by language. Keep
        // every item reachable by materializing the groups it used to imply.
        for item in &mut items {
            if item.group.is_empty() || !groups.iter().any(|g| g.name == item.group) {
                let name = if item.group.is_empty() {
                    item.contexts
                        .iter()
                        .map(String::as_str)
                        .find(|context| *context != EVERYWHERE_CONTEXT)
                        .map(default_group_name)
                        .unwrap_or_else(|| default_group_name(""))
                } else {
                    item.group.clone()
                };
                if !groups.iter().any(|g| g.name == name) {
                    groups.push(LiveTemplateGroup { name: name.clone() });
                }
                item.group = name;
            }
        }
        Ok(Self { key, groups, items })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TemplateFile {
    /// Suffix after the user-supplied file stem. Never a directory or path.
    pub extension: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileTemplate {
    pub name: String,
    pub file: TemplateFile,
    pub children: Vec<TemplateFile>,
    pub reformat: bool,
    pub live: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileTemplates {
    pub header: String,
    pub items: Vec<FileTemplate>,
}
impl Default for FileTemplates {
    fn default() -> Self {
        Self {
            header: String::new(),
            items: [
                ("ArkTS File", "ets", ""),
                ("TypeScript File", "ts", ""),
                ("C++ Source File", "cpp", ""),
                ("JSON5 File", "json5", "{\n}\n"),
                ("JavaScript File", "js", ""),
                (
                    "HML File",
                    "hml",
                    "<div class=\"container\">\n  <text>{{message}}</text>\n</div>\n",
                ),
                (
                    "CSS File",
                    "css",
                    ".container {\n  width: 100%;\n  height: 100%;\n}\n",
                ),
            ]
            .into_iter()
            .map(|(name, extension, text)| FileTemplate {
                name: name.into(),
                file: TemplateFile {
                    extension: extension.into(),
                    text: text.into(),
                },
                ..Default::default()
            })
            .collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TodoIcon {
    #[default]
    Check,
    Question,
    Important,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TodoEffect {
    Underline,
    BoldUnderline,
    Wave,
    #[default]
    Border,
    Strikeout,
    Dotted,
    Faded,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TodoRule {
    pub pattern: String,
    pub case_sensitive: bool,
    pub icon: TodoIcon,
    pub stripe: String,
    pub custom_colors: bool,
    pub effect: TodoEffect,
    pub effect_color: String,
    pub foreground: String,
    pub background: String,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TodoFilter {
    pub name: String,
    pub patterns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TodoRules {
    pub multiline: bool,
    pub rules: Vec<TodoRule>,
    pub filters: Vec<TodoFilter>,
}
impl Default for TodoRules {
    fn default() -> Self {
        Self {
            multiline: true,
            rules: [r"\btodo\b.*", r"\bfixme\b.*"]
                .into_iter()
                .map(|pattern| TodoRule {
                    pattern: pattern.into(),
                    ..Default::default()
                })
                .collect(),
            filters: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_customization_sections_keep_builtins_and_project_markers() {
        let mut custom: CustomizationPreferences = serde_json::from_str("{}").unwrap();
        assert_eq!(custom, CustomizationPreferences::default());
        assert!(custom.todo.is_none());
        custom.todo = Some(TodoRules::default());
        custom.live_templates.key = ExpansionKey::Space;
        custom.file_templates.header = "// Example".to_string();
        let serialized = serde_json::to_string(&custom).unwrap();
        assert_eq!(
            serde_json::from_str::<CustomizationPreferences>(&serialized).unwrap(),
            custom
        );
    }

    #[test]
    fn live_template_restore_adds_only_missing_defaults_and_preserves_customizations() {
        let mut templates = LiveTemplates::default();
        assert!(templates.has_all_defaults());
        let restore_noop = templates.clone();
        templates.restore_missing_defaults();
        assert_eq!(templates, restore_noop);

        // Edit a built-in, add custom group/template/context/variables, then
        // remove one built-in.
        templates.items[0].text = "console.warn($END$)".into();
        templates.items[0].variables = vec![LiveTemplateVariable {
            name: "TAG".into(),
            default: "tag".into(),
        }];
        templates.groups.push(LiveTemplateGroup {
            name: "Logging".into(),
        });
        templates.items.push(LiveTemplate {
            group: "Logging".into(),
            contexts: vec!["typescript".into(), "cpp".into()],
            abbreviation: "mylog".into(),
            text: "log($VALUE$)".into(),
            variables: vec![LiveTemplateVariable {
                name: "VALUE".into(),
                default: "v".into(),
            }],
            ..Default::default()
        });
        let removed = templates.items.remove(1);
        assert!(!templates.has_all_defaults());

        let before: Vec<_> = templates
            .items
            .iter()
            .filter(|item| item.abbreviation != removed.abbreviation)
            .cloned()
            .collect();
        templates.restore_missing_defaults();
        assert!(templates.has_all_defaults());
        assert_eq!(templates.items.len(), before.len() + 1);
        assert_eq!(
            templates
                .items
                .iter()
                .filter(|item| item.abbreviation == "mylog")
                .count(),
            1
        );
        assert!(
            templates
                .items
                .iter()
                .any(|item| item.group == "Logging" && item.contexts == ["typescript", "cpp"])
        );
        assert!(templates.groups.iter().any(|g| g.name == "Logging"));
        assert_eq!(templates.items[0].text, "console.warn($END$)");
        assert_eq!(templates.items[0].variables[0].default, "tag");
        assert!(templates.items.iter().any(|item| item == &removed));
        assert_eq!(
            templates
                .items
                .iter()
                .filter(|item| item.abbreviation == removed.abbreviation)
                .count(),
            1
        );
    }

    #[test]
    fn live_templates_migrate_language_groups_and_preserve_custom_groups() {
        let legacy = r#"{
            "key": "Space",
            "items": [
                {"language": "arkts", "abbreviation": "a", "text": "a($END$)"},
                {"language": "typescript", "abbreviation": "b", "text": "b($END$)"},
                {"language": "arkts", "abbreviation": "c", "text": "c($END$)"}
            ]
        }"#;
        let mut templates: LiveTemplates = serde_json::from_str(legacy).unwrap();
        assert_eq!(templates.key, ExpansionKey::Space);
        let names: Vec<&str> = templates.groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["ArkTS", "TypeScript"]);
        assert_eq!(templates.items[0].group, "ArkTS");
        assert_eq!(templates.items[1].group, "TypeScript");
        assert_eq!(templates.items[2].group, "ArkTS");
        assert_eq!(templates.items[0].contexts, ["arkts"]);
        // The same language may live in independently named groups, and
        // group membership survives serialization.
        templates.groups.push(LiveTemplateGroup {
            name: "Logging".into(),
        });
        templates.items[2].group = "Logging".into();
        let json = serde_json::to_string(&templates).unwrap();
        let restored: LiveTemplates = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, templates);
        assert_eq!(restored.items[2].group, "Logging");
        assert_eq!(restored.items[2].contexts, ["arkts"]);
    }

    #[test]
    fn live_template_reformat_defaults_off_for_legacy_and_roundtrips() {
        let legacy: LiveTemplate =
            serde_json::from_str(r#"{"abbreviation":"logd","text":"console.debug($END$)"}"#)
                .unwrap();
        assert!(!legacy.reformat);
        let enabled = LiveTemplate {
            reformat: true,
            abbreviation: "row".into(),
            text: "Row(){\n$END$\n}".into(),
            ..Default::default()
        };
        let json = serde_json::to_string(&enabled).unwrap();
        let restored: LiveTemplate = serde_json::from_str(&json).unwrap();
        assert!(restored.reformat);
        assert_eq!(restored, enabled);
        let legacy_items: LiveTemplates = serde_json::from_str(
            r#"{"items":[{"language":"arkts","abbreviation":"a","text":"a($END$)"}]}"#,
        )
        .unwrap();
        assert!(!legacy_items.items[0].reformat);
    }

    #[test]
    fn legacy_single_language_templates_load_as_contexts() {
        let legacy = r#"{"language":"arkts","abbreviation":"logd","text":"console.debug($END$)"}"#;
        let template: LiveTemplate = serde_json::from_str(legacy).unwrap();
        assert_eq!(template.contexts, ["arkts"]);
        assert_eq!(template.group, "ArkTS");
        assert!(template.applies_to("arkts"));
        assert!(!template.applies_to("typescript"));

        let general = r#"{"language":"","abbreviation":"all","text":"x"}"#;
        let template: LiveTemplate = serde_json::from_str(general).unwrap();
        assert_eq!(template.contexts, [EVERYWHERE_CONTEXT]);
        assert_eq!(template.group, "General");
        assert!(template.applies_to("arkts"));
        assert!(template.applies_to("rust"));
    }

    #[test]
    fn detects_user_variables_once_and_ignores_end_escapes_and_builtins() {
        let text = r"$HELLO$ $END$ $HELLO$ ${WORLD} $$ESCAPED$ \$SKIP$ ${N:default} $FILE_NAME$ $project1$";
        assert_eq!(template_variables(text), ["HELLO", "WORLD", "project1"]);
        let defined = vec![LiveTemplateVariable {
            name: "HELLO".into(),
            default: "hi".into(),
        }];
        let json = serde_json::to_string(&LiveTemplate {
            text: text.into(),
            variables: defined,
            ..Default::default()
        })
        .unwrap();
        let restored: LiveTemplate = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.variables[0].default, "hi");
    }

    #[test]
    fn effective_variables_keep_configured_order_and_follow_body_edits() {
        let configured = vec![
            LiveTemplateVariable {
                name: "B".into(),
                default: "two".into(),
            },
            LiveTemplateVariable {
                name: "GONE".into(),
                default: "stale".into(),
            },
            LiveTemplateVariable {
                name: "A".into(),
                default: "one".into(),
            },
        ];
        let merged = effective_template_variables("$A$ $B$ $C$ $A$", &configured);
        let summary: Vec<(&str, &str)> = merged
            .iter()
            .map(|v| (v.name.as_str(), v.default.as_str()))
            .collect();
        assert_eq!(summary, [("B", "two"), ("A", "one"), ("C", "")]);
        let removed = effective_template_variables("$A$", &configured);
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].name, "A");
        assert_eq!(removed[0].default, "one");
        let cleared = effective_template_variables("   ", &configured);
        assert_eq!(cleared.len(), 3);
        assert_eq!(cleared[0].name, "B");
        assert_eq!(cleared[0].default, "two");
        let plain = effective_template_variables("plain text", &configured);
        assert!(plain.is_empty());
    }

    #[test]
    fn variable_names_validate_and_renames_preserve_escapes() {
        assert!(valid_template_variable_name("HELLO_2"));
        assert!(valid_template_variable_name("_x"));
        assert!(!valid_template_variable_name(""));
        assert!(!valid_template_variable_name("2VAR"));
        assert!(!valid_template_variable_name("A B"));
        assert!(!valid_template_variable_name("END"));
        assert!(!valid_template_variable_name("FILE_NAME"));
        assert!(valid_template_variables(&[
            LiveTemplateVariable {
                name: "A".into(),
                default: String::new(),
            },
            LiveTemplateVariable {
                name: "B".into(),
                default: String::new(),
            },
        ]));
        assert!(!valid_template_variables(&[
            LiveTemplateVariable {
                name: "A".into(),
                default: String::new(),
            },
            LiveTemplateVariable {
                name: "A".into(),
                default: String::new(),
            },
        ]));
        assert!(!valid_template_variables(&[LiveTemplateVariable {
            name: " ".into(),
            default: String::new(),
        }]));
        let renamed = rename_template_variables(
            r"$A$ ${B} \$A$ $END$",
            &[("A".into(), "B".into()), ("B".into(), "A".into())],
        );
        assert_eq!(renamed, r"$B$ ${A} \$A$ $END$");
    }

    #[test]
    fn multiple_contexts_roundtrip_and_distinguish_unset_from_everywhere() {
        let template = LiveTemplate {
            group: "Team".into(),
            contexts: vec!["arkts".into(), "typescript".into()],
            abbreviation: "log".into(),
            text: "x".into(),
            description: "d".into(),
            ..Default::default()
        };
        let json = serde_json::to_string(&template).unwrap();
        let parsed: LiveTemplate = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, template);
        assert_eq!(parsed.group, "Team");
        assert!(parsed.applies_to("arkts"));
        assert!(parsed.applies_to("typescript"));
        assert!(!parsed.applies_to("javascript"));

        let unset = LiveTemplate::default();
        assert!(unset.contexts.is_empty());
        assert!(!unset.applies_to("arkts"));
        let everywhere = LiveTemplate {
            contexts: vec![EVERYWHERE_CONTEXT.into()],
            ..Default::default()
        };
        assert!(everywhere.applies_to("arkts"));
        assert!(everywhere.applies_to("rust"));
        let normalized: LiveTemplate = serde_json::from_str(
            r#"{"contexts":["arkts","*","typescript","arkts"],"abbreviation":"x"}"#,
        )
        .unwrap();
        assert_eq!(normalized.contexts, [EVERYWHERE_CONTEXT]);
        assert_eq!(normalized.group, "General");
    }
}
