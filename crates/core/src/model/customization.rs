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

/// Whether two live-template context lists can both apply to at least one
/// editor language. Empty contexts apply nowhere; [`EVERYWHERE_CONTEXT`]
/// overlaps every non-empty context list.
pub fn live_template_contexts_overlap(a: &[String], b: &[String]) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a.iter().any(|context| context == EVERYWHERE_CONTEXT)
        || b.iter().any(|context| context == EVERYWHERE_CONTEXT)
    {
        return true;
    }
    a.iter().any(|context| b.contains(context))
}

/// Whether `abbreviation` is already used by a template in `contexts`'
/// language scope. Empty contexts only collide with other empty-context
/// templates so drafts without applicable contexts still get distinct labels.
pub fn live_template_abbreviation_taken(
    items: &[LiveTemplate],
    abbreviation: &str,
    contexts: &[String],
) -> bool {
    items.iter().any(|item| {
        item.abbreviation == abbreviation
            && (live_template_contexts_overlap(&item.contexts, contexts)
                || (item.contexts.is_empty() && contexts.is_empty()))
    })
}

fn live_template_copy_base(abbreviation: &str) -> String {
    let cleaned: String = abbreviation
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    let stem = cleaned.trim_end_matches(|ch: char| ch.is_ascii_digit());
    if stem.ends_with("_copy") {
        stem.to_owned()
    } else {
        format!("{cleaned}_copy")
    }
}

/// Suggest a non-empty abbreviation without spaces for duplicating a template
/// in `contexts`. Existing names in disjoint contexts do not block it; repeated
/// collisions advance through `_copy`, `_copy1`, `_copy2`, ... without
/// stacking suffixes or parsing arbitrarily long numeric tails.
pub fn unique_live_template_abbreviation(
    abbreviation: &str,
    contexts: &[String],
    items: &[LiveTemplate],
) -> String {
    let base = live_template_copy_base(abbreviation);
    if !live_template_abbreviation_taken(items, &base, contexts) {
        return base;
    }
    // Every existing item can occupy at most one candidate, so the finite
    // list guarantees a free suffix.
    for suffix in 1..=items.len().saturating_add(1) {
        let candidate = format!("{base}{suffix}");
        if !live_template_abbreviation_taken(items, &candidate, contexts) {
            return candidate;
        }
    }
    format!("{base}{}", items.len().saturating_add(2))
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

/// Name reserved for the built-in file template scheme. Named project schemes
/// cannot use this name case-insensitively; the active default scheme is
/// represented by an empty `active_scheme`.
pub const DEFAULT_FILE_TEMPLATE_SCHEME: &str = "Default";

/// A reusable named snippet expanded wherever a file template or child file
/// contains `#parse("Name")`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileTemplateInclude {
    pub name: String,
    pub text: String,
}

/// A named project file template scheme. The built-in default scheme keeps
/// using `FileTemplates`' top-level legacy fields so older preferences load
/// and serialize without migration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileTemplateScheme {
    pub name: String,
    pub header: String,
    pub items: Vec<FileTemplate>,
    pub includes: Vec<FileTemplateInclude>,
}

/// Structured include expansion failure. File templates and children reference
/// snippets with the literal form `#parse("Name")`; nested references expand
/// depth-first in source order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IncludeError {
    Missing { include: String },
    Cyclic { path: Vec<String> },
}

impl std::fmt::Display for IncludeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing { include } => write!(f, "missing include {include:?}"),
            Self::Cyclic { path } => write!(f, "cyclic include reference {}", path.join(" -> ")),
        }
    }
}

impl std::error::Error for IncludeError {}

/// A diagnostic tied to the template file or include that produced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileTemplateIncludeDiagnostic {
    pub source: String,
    pub error: IncludeError,
}

/// Whether `name` can be used as a file template include name. Include names
/// are stored trimmed, cannot contain control characters or double quotes (the
/// reference delimiter), and are referenced verbatim inside `#parse("...")`.
pub fn valid_include_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && !name.contains('"')
        && !name.chars().any(char::is_control)
}

/// Whether `name` can be used as a named project file template scheme.
pub fn valid_file_template_scheme_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && !name.chars().any(char::is_control)
        && !name.eq_ignore_ascii_case(DEFAULT_FILE_TEMPLATE_SCHEME)
}

/// The base name used when looking for an available copy name. A trailing
/// ` (N)` generated by repeated duplication (N at least 2) is removed so
/// copying a copy continues the sequence instead of nesting suffixes.
fn file_template_copy_base(name: &str) -> &str {
    let trimmed = name.trim();
    let Some(open) = trimmed.rfind(" (") else {
        return trimmed;
    };
    if !trimmed.ends_with(')') || open == 0 {
        return trimmed;
    }
    let digits = &trimmed[open + 2..trimmed.len() - 1];
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return trimmed;
    }
    if digits.parse::<u64>().is_ok_and(|number| number >= 2) {
        &trimmed[..open]
    } else {
        trimmed
    }
}

/// Pick an available name for a copy of the file template `name` among the
/// template names already used in the same scheme. Names compare trimmed and
/// case-insensitively, matching file template validation. Suffixes start at
/// `(2)` and reuse the lowest free number when earlier copies were deleted.
pub fn available_file_template_name<'a>(
    name: &str,
    existing: impl IntoIterator<Item = &'a str>,
) -> String {
    let base = file_template_copy_base(name);
    let taken: std::collections::HashSet<String> = existing
        .into_iter()
        .map(|existing| existing.trim().to_lowercase())
        .collect();
    let mut suffix = 2u64;
    loop {
        let candidate = format!("{base} ({suffix})");
        if !taken.contains(&candidate.trim().to_lowercase()) {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

fn expand_includes_into(
    text: &str,
    includes: &[FileTemplateInclude],
    stack: &mut Vec<String>,
    out: &mut String,
) -> Result<(), IncludeError> {
    const PREFIX: &str = "#parse(\"";
    let mut cursor = 0usize;
    while let Some(offset) = text[cursor..].find(PREFIX) {
        let start = cursor + offset;
        let name_start = start + PREFIX.len();
        let Some(relative_end) = text[name_start..].find("\")") else {
            out.push_str(&text[cursor..]);
            return Ok(());
        };
        let name_end = name_start + relative_end;
        let name = text[name_start..name_end].trim();
        let after = name_end + 2;
        out.push_str(&text[cursor..start]);
        let Some(include) = includes.iter().find(|include| include.name.trim() == name) else {
            return Err(IncludeError::Missing {
                include: name.to_owned(),
            });
        };
        if let Some(position) = stack.iter().position(|active| active == name) {
            let mut path = stack[position..].to_vec();
            path.push(name.to_owned());
            return Err(IncludeError::Cyclic { path });
        }
        stack.push(name.to_owned());
        expand_includes_into(&include.text, includes, stack, out)?;
        stack.pop();
        cursor = after;
    }
    out.push_str(&text[cursor..]);
    Ok(())
}

/// Expand `#parse("Name")` references in a file template body or include.
/// Nested references are resolved depth-first at the reference position, so
/// output preserves reference order. Missing names and cycles return explicit
/// diagnostics instead of leaving literal references in generated files.
pub fn expand_file_template_includes(
    text: &str,
    includes: &[FileTemplateInclude],
) -> Result<String, IncludeError> {
    let mut out = String::with_capacity(text.len());
    let mut stack = Vec::new();
    expand_includes_into(text, includes, &mut stack, &mut out)?;
    Ok(out)
}

fn template_source(template: &FileTemplate, child: Option<&TemplateFile>) -> String {
    let name = template.name.trim();
    let name = if name.is_empty() { "Untitled" } else { name };
    match child {
        Some(child) if !child.extension.trim().is_empty() => {
            format!("{name}.{}", child.extension.trim())
        }
        _ => name.to_owned(),
    }
}

/// All include diagnostics for one scheme, in template/child declaration order
/// followed by include declaration order. Duplicate errors are reported once.
pub fn file_template_include_diagnostics(
    items: &[FileTemplate],
    includes: &[FileTemplateInclude],
) -> Vec<FileTemplateIncludeDiagnostic> {
    let mut diagnostics: Vec<FileTemplateIncludeDiagnostic> = Vec::new();
    let mut report = |source: String, error: IncludeError| {
        if !diagnostics.iter().any(|existing| existing.error == error) {
            diagnostics.push(FileTemplateIncludeDiagnostic { source, error });
        }
    };
    for template in items {
        if let Err(error) = expand_file_template_includes(&template.file.text, includes) {
            report(template_source(template, None), error);
        }
        for child in &template.children {
            if let Err(error) = expand_file_template_includes(&child.text, includes) {
                report(template_source(template, Some(child)), error);
            }
        }
    }
    for include in includes {
        if let Err(error) = expand_file_template_includes(&include.text, includes) {
            report(include.name.clone(), error);
        }
    }
    diagnostics
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileTemplates {
    /// Built-in/default scheme content. Legacy preferences store it here.
    pub header: String,
    pub items: Vec<FileTemplate>,
    /// Named reusable snippets of the active scheme (or default scheme when
    /// `active_scheme` is empty).
    pub includes: Vec<FileTemplateInclude>,
    /// Empty selects the built-in default scheme; otherwise a scheme name.
    pub active_scheme: String,
    /// Named project schemes, stored independently from the default scheme.
    pub schemes: Vec<FileTemplateScheme>,
}
impl Default for FileTemplates {
    fn default() -> Self {
        Self {
            header: String::new(),
            includes: Vec::new(),
            active_scheme: String::new(),
            schemes: Vec::new(),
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

impl FileTemplates {
    /// The active named project scheme, or `None` for the built-in default.
    pub fn active_scheme(&self) -> Option<&FileTemplateScheme> {
        if self.active_scheme.is_empty() {
            return None;
        }
        self.schemes
            .iter()
            .find(|scheme| scheme.name == self.active_scheme)
    }

    /// Effective file header for the active scheme, preserving the legacy
    /// top-level header for the default scheme.
    pub fn header(&self) -> &str {
        self.active_scheme()
            .map(|scheme| scheme.header.as_str())
            .unwrap_or(&self.header)
    }

    pub fn items(&self) -> &[FileTemplate] {
        self.active_scheme()
            .map(|scheme| scheme.items.as_slice())
            .unwrap_or(&self.items)
    }

    pub fn includes(&self) -> &[FileTemplateInclude] {
        self.active_scheme()
            .map(|scheme| scheme.includes.as_slice())
            .unwrap_or(&self.includes)
    }

    pub fn header_mut(&mut self) -> &mut String {
        if self.active_scheme.is_empty() {
            &mut self.header
        } else {
            let name = self.active_scheme.clone();
            if let Some(scheme) = self.schemes.iter_mut().find(|scheme| scheme.name == name) {
                &mut scheme.header
            } else {
                &mut self.header
            }
        }
    }

    pub fn items_mut(&mut self) -> &mut Vec<FileTemplate> {
        if self.active_scheme.is_empty() {
            &mut self.items
        } else {
            let name = self.active_scheme.clone();
            if let Some(scheme) = self.schemes.iter_mut().find(|scheme| scheme.name == name) {
                &mut scheme.items
            } else {
                &mut self.items
            }
        }
    }

    pub fn includes_mut(&mut self) -> &mut Vec<FileTemplateInclude> {
        if self.active_scheme.is_empty() {
            &mut self.includes
        } else {
            let name = self.active_scheme.clone();
            if let Some(scheme) = self.schemes.iter_mut().find(|scheme| scheme.name == name) {
                &mut scheme.includes
            } else {
                &mut self.includes
            }
        }
    }

    /// Whether a named project scheme already uses `name`, ignoring ASCII case.
    pub fn scheme_exists(&self, name: &str) -> bool {
        self.schemes
            .iter()
            .any(|scheme| scheme.name.eq_ignore_ascii_case(name))
    }

    /// Select the built-in default scheme (`name` empty) or a named scheme.
    /// Unknown names leave the current selection unchanged.
    pub fn select_scheme(&mut self, name: &str) {
        if name.is_empty() || self.schemes.iter().any(|scheme| scheme.name == name) {
            self.active_scheme = name.to_owned();
        }
    }

    /// Create a named project scheme as a copy of the current scheme and make
    /// it active. Rejects invalid, reserved, or duplicate names.
    pub fn create_scheme(&mut self, name: &str) -> bool {
        let name = name.trim();
        if !valid_file_template_scheme_name(name) || self.scheme_exists(name) {
            return false;
        }
        let scheme = FileTemplateScheme {
            name: name.to_owned(),
            header: self.header().to_owned(),
            items: self.items().to_vec(),
            includes: self.includes().to_vec(),
        };
        self.schemes.push(scheme);
        self.active_scheme = name.to_owned();
        true
    }

    /// Delete the active named project scheme and return to the default scheme.
    pub fn delete_active_scheme(&mut self) -> bool {
        if self.active_scheme.is_empty() {
            return false;
        }
        let name = std::mem::take(&mut self.active_scheme);
        let before = self.schemes.len();
        self.schemes.retain(|scheme| scheme.name != name);
        self.schemes.len() != before
    }

    /// Include diagnostics for the active scheme's templates and includes.
    pub fn include_diagnostics(&self) -> Vec<FileTemplateIncludeDiagnostic> {
        file_template_include_diagnostics(self.items(), self.includes())
    }

    /// Available unique copy name for `name` within the active scheme.
    pub fn available_duplicate_name(&self, name: &str) -> String {
        available_file_template_name(name, self.items().iter().map(|item| item.name.as_str()))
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
    fn live_template_duplicate_abbreviations_stay_unique_in_context_scope() {
        let template = |contexts: &[&str], abbreviation: &str| LiveTemplate {
            group: "ArkTS".into(),
            contexts: contexts.iter().map(|c| (*c).to_owned()).collect(),
            abbreviation: abbreviation.into(),
            text: "x($END$)".into(),
            ..Default::default()
        };
        let arkts = vec!["arkts".to_owned()];
        let typescript = vec!["typescript".to_owned()];
        let everywhere = vec![EVERYWHERE_CONTEXT.to_owned()];
        let empty = Vec::new();
        assert!(live_template_contexts_overlap(&arkts, &arkts));
        assert!(!live_template_contexts_overlap(&arkts, &typescript));
        assert!(!live_template_contexts_overlap(&arkts, &empty));
        assert!(live_template_contexts_overlap(&everywhere, &typescript));

        let items = vec![template(&["arkts"], "logd")];
        assert_eq!(
            unique_live_template_abbreviation("logd", &arkts, &items),
            "logd_copy"
        );
        let items = vec![
            template(&["arkts"], "logd"),
            template(&["arkts"], "logd_copy"),
        ];
        assert_eq!(
            unique_live_template_abbreviation("logd", &arkts, &items),
            "logd_copy1"
        );
        assert_eq!(
            unique_live_template_abbreviation("logd_copy", &arkts, &items),
            "logd_copy1"
        );
        assert_eq!(
            unique_live_template_abbreviation("logd_copy1", &arkts, &items),
            "logd_copy1"
        );
        let items = vec![
            template(&["arkts"], "logd"),
            template(&["arkts"], "logd_copy"),
            template(&["arkts"], "logd_copy1"),
        ];
        assert_eq!(
            unique_live_template_abbreviation("logd_copy1", &arkts, &items),
            "logd_copy2"
        );
        assert_eq!(
            unique_live_template_abbreviation("logd_copy", &arkts, &items),
            "logd_copy2"
        );
        assert_eq!(
            unique_live_template_abbreviation("logd", &typescript, &items),
            "logd_copy"
        );
        assert_eq!(
            unique_live_template_abbreviation("logd", &everywhere, &items),
            "logd_copy2"
        );

        let numeric = vec![
            template(&["arkts"], "logd2"),
            template(&["arkts"], "logd2_copy"),
        ];
        assert_eq!(
            unique_live_template_abbreviation("logd2", &arkts, &numeric),
            "logd2_copy1"
        );
        let long = format!("logd_copy{}", "9".repeat(64));
        let long_items = vec![
            template(&["arkts"], &long),
            template(&["arkts"], "logd_copy"),
        ];
        assert_eq!(
            unique_live_template_abbreviation(&long, &arkts, &long_items),
            "logd_copy1"
        );
        assert_eq!(
            unique_live_template_abbreviation("my log", &arkts, &[]),
            "mylog_copy"
        );
        assert_eq!(
            unique_live_template_abbreviation("   ", &arkts, &[]),
            "_copy"
        );
        let no_contexts = vec![template(&[], "logd"), template(&[], "logd_copy")];
        assert_eq!(
            unique_live_template_abbreviation("logd", &empty, &no_contexts),
            "logd_copy1"
        );
        assert_eq!(
            unique_live_template_abbreviation("logd", &arkts, &no_contexts),
            "logd_copy"
        );
        assert!(live_template_abbreviation_taken(
            &no_contexts,
            "logd_copy",
            &empty
        ));
        assert!(!live_template_abbreviation_taken(
            &no_contexts,
            "logd_copy",
            &arkts
        ));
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

    #[test]
    fn legacy_file_templates_load_into_default_scheme_with_new_defaults() {
        let legacy = r#"{
            "header": "// legacy",
            "items": [
                {"name": "Custom", "file": {"extension": "ets", "text": "body"}}
            ]
        }"#;
        let templates: FileTemplates = serde_json::from_str(legacy).unwrap();
        assert_eq!(templates.header(), "// legacy");
        assert_eq!(templates.items().len(), 1);
        assert_eq!(templates.items()[0].name, "Custom");
        assert!(templates.includes().is_empty());
        assert!(templates.schemes.is_empty());
        assert!(templates.active_scheme.is_empty());
        let encoded = serde_json::to_string(&templates).unwrap();
        assert_eq!(
            serde_json::from_str::<FileTemplates>(&encoded).unwrap(),
            templates
        );

        let mut custom = CustomizationPreferences::default();
        custom.file_templates.header = "// header".into();
        let encoded = serde_json::to_string(&custom).unwrap();
        assert_eq!(
            serde_json::from_str::<CustomizationPreferences>(&encoded).unwrap(),
            custom
        );
    }

    #[test]
    fn project_schemes_isolate_content_and_switch_without_touching_default() {
        let mut templates = FileTemplates {
            header: "// default".into(),
            includes: vec![FileTemplateInclude {
                name: "Header".into(),
                text: "// include".into(),
            }],
            ..Default::default()
        };
        assert!(!templates.create_scheme("Default"));
        assert!(templates.create_scheme("Project"));
        assert_eq!(templates.active_scheme, "Project");
        assert!(!templates.create_scheme("project"));
        assert_eq!(templates.header(), "// default");
        assert_eq!(templates.includes().len(), 1);
        *templates.header_mut() = "// project".into();
        templates.items_mut().first_mut().unwrap().file.text = "project body".into();
        templates.includes_mut().push(FileTemplateInclude {
            name: "Extra".into(),
            text: "extra".into(),
        });
        templates.select_scheme("");
        assert_eq!(templates.header(), "// default");
        assert_eq!(templates.items()[0].file.text, "");
        assert_eq!(templates.includes().len(), 1);
        templates.select_scheme("Project");
        assert_eq!(templates.header(), "// project");
        assert_eq!(templates.items()[0].file.text, "project body");
        assert_eq!(templates.includes().len(), 2);
        let encoded = serde_json::to_string(&templates).unwrap();
        assert_eq!(
            serde_json::from_str::<FileTemplates>(&encoded).unwrap(),
            templates
        );
        assert!(templates.delete_active_scheme());
        assert!(templates.active_scheme.is_empty());
        assert_eq!(templates.header(), "// default");
        assert!(!templates.delete_active_scheme());
    }

    #[test]
    fn include_expansion_preserves_reference_order_nesting_and_repetition() {
        let includes = vec![
            FileTemplateInclude {
                name: "Banner".into(),
                text: "// ${NAME}\n".into(),
            },
            FileTemplateInclude {
                name: "Body".into(),
                text: "class ${NAME} {}\n".into(),
            },
            FileTemplateInclude {
                name: "Both".into(),
                text: "#parse(\"Banner\")#parse(\"Body\")".into(),
            },
        ];
        let expanded = expand_file_template_includes(
            "start\n#parse(\"Body\")#parse(\"Both\")#parse(\"Body\")end",
            &includes,
        )
        .unwrap();
        assert_eq!(
            expanded,
            "start\nclass ${NAME} {}\n// ${NAME}\nclass ${NAME} {}\nclass ${NAME} {}\nend"
        );
        assert_eq!(
            expand_file_template_includes("plain #parse(text)", &includes).unwrap(),
            "plain #parse(text)"
        );
    }

    #[test]
    fn include_diagnostics_explicitly_report_missing_and_cyclic_references() {
        let includes = vec![
            FileTemplateInclude {
                name: "Loop".into(),
                text: "#parse(\"Next\")".into(),
            },
            FileTemplateInclude {
                name: "Next".into(),
                text: "#parse(\"Loop\")".into(),
            },
        ];
        assert_eq!(
            expand_file_template_includes("#parse(\"Absent\")", &includes),
            Err(IncludeError::Missing {
                include: "Absent".into()
            })
        );
        assert_eq!(
            expand_file_template_includes("#parse(\"Loop\")", &includes),
            Err(IncludeError::Cyclic {
                path: vec!["Loop".into(), "Next".into(), "Loop".into()]
            })
        );

        let includes = vec![
            FileTemplateInclude {
                name: "A".into(),
                text: "#parse(\"B\")".into(),
            },
            FileTemplateInclude {
                name: "B".into(),
                text: "#parse(\"A\")".into(),
            },
        ];
        let template = FileTemplate {
            name: "ArkTS File".into(),
            file: TemplateFile {
                extension: "ets".into(),
                text: "#parse(\"A\")".into(),
            },
            children: vec![TemplateFile {
                extension: "test.ets".into(),
                text: "#parse(\"Missing\")".into(),
            }],
            ..Default::default()
        };
        let diagnostics = file_template_include_diagnostics(&[template], &includes);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.source == "ArkTS File"
                && diagnostic.error
                    == IncludeError::Cyclic {
                        path: vec!["A".into(), "B".into(), "A".into()],
                    }
        }));
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.source == "ArkTS File.test.ets"
                && diagnostic.error
                    == IncludeError::Missing {
                        include: "Missing".into(),
                    }
        }));
    }

    #[test]
    fn include_and_scheme_names_reject_reserved_or_delimited_values() {
        assert!(valid_include_name("Banner"));
        assert!(valid_include_name("File Header"));
        assert!(!valid_include_name(""));
        assert!(!valid_include_name(" Banner"));
        assert!(!valid_include_name("Bad\"Name"));
        assert!(!valid_include_name("Bad\nName"));
        assert!(valid_file_template_scheme_name("Project"));
        assert!(!valid_file_template_scheme_name("Default"));
        assert!(!valid_file_template_scheme_name(" default "));
        assert!(!valid_file_template_scheme_name(""));
    }

    #[test]
    fn available_file_template_name_avoids_collisions_and_reuses_deleted_numbers() {
        let name = |source: &str, existing: &[&str]| {
            available_file_template_name(source, existing.iter().copied())
        };
        assert_eq!(name("ArkTS File", &["ArkTS File"]), "ArkTS File (2)");
        assert_eq!(
            name("ArkTS File", &["ArkTS File", "ArkTS File (2)"]),
            "ArkTS File (3)"
        );
        // Copying a generated copy continues the sequence instead of nesting.
        assert_eq!(
            name(
                "ArkTS File (2)",
                &["ArkTS File", "ArkTS File (2)", "ArkTS File (3)"]
            ),
            "ArkTS File (4)"
        );
        // The lowest free number is reused after deleting a middle copy.
        assert_eq!(
            name("ArkTS File (3)", &["ArkTS File", "ArkTS File (3)"]),
            "ArkTS File (2)"
        );
        // Uniqueness matches validation: trimmed and case-insensitive.
        assert_eq!(
            name("ArkTS File", &["ArkTS File", "  arkts file (2) "]),
            "ArkTS File (3)"
        );
        // A parenthesized non-copy suffix belongs to the base name.
        assert_eq!(name("Version (1)", &["Version (1)"]), "Version (1) (2)");
    }

    #[test]
    fn available_duplicate_name_scopes_to_the_active_scheme() {
        let mut templates = FileTemplates::default();
        assert_eq!(
            templates.available_duplicate_name("ArkTS File"),
            "ArkTS File (2)"
        );
        assert!(templates.create_scheme("Project"));
        templates.items_mut().push(FileTemplate {
            name: "ArkTS File (2)".into(),
            ..Default::default()
        });
        assert_eq!(
            templates.available_duplicate_name("ArkTS File"),
            "ArkTS File (3)"
        );
        templates.select_scheme("");
        assert_eq!(
            templates.available_duplicate_name("ArkTS File"),
            "ArkTS File (2)"
        );
    }
}
