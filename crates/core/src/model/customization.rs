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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveTemplate {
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
            language: "arkts".into(),
            abbreviation: String::new(),
            description: String::new(),
            text: String::new(),
            enabled: true,
            key: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveTemplates {
    pub key: ExpansionKey,
    pub items: Vec<LiveTemplate>,
}
impl Default for LiveTemplates {
    fn default() -> Self {
        Self {
            key: ExpansionKey::Tab,
            items: [
                ("arkts", "logd", "console.debug($END$)"),
                ("arkts", "arkrow", "Row() {\n  $END$\n}"),
                ("typescript", "clog", "console.log($END$)"),
                ("cpp", "cout", "std::cout << $END$ << std::endl;"),
                ("rust", "prln", "println!(\"$END$\");"),
            ]
            .into_iter()
            .map(|(language, abbreviation, text)| LiveTemplate {
                language: language.into(),
                abbreviation: abbreviation.into(),
                text: text.into(),
                ..Default::default()
            })
            .collect(),
        }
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
}
