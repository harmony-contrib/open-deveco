//! Portable editor preferences. Templates are plain text, never scripts or paths.
use serde::{Deserialize, Serialize};

use super::templates::PostfixTemplate;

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

/// A user-named folder in the Live Templates tree. Its name is independent
/// of the language contexts of the templates it contains.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveTemplateGroup {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveTemplate {
    pub group: String,
    pub language: String,
    pub abbreviation: String,
    pub description: String,
    pub text: String,
    pub enabled: bool,
    pub key: Option<ExpansionKey>,
}
impl Default for LiveTemplate {
    fn default() -> Self {
        Self {
            group: String::new(),
            language: "arkts".into(),
            abbreviation: String::new(),
            description: String::new(),
            text: String::new(),
            enabled: true,
            key: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LiveTemplates {
    pub key: ExpansionKey,
    pub groups: Vec<LiveTemplateGroup>,
    pub items: Vec<LiveTemplate>,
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
            language: language.into(),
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
                    default_group_name(&item.language)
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
        assert_eq!(restored.items[2].language, "arkts");
    }
}
